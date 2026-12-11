//! The OpenCode engine: the steps that only OpenCode needs, around the shared run lifecycle in
//! `ai.rs`. It creates a session, submits the prompt, waits for the outcome and archives the session.
//! Every other agent runs as a child process instead (see `cli.rs`).
use super::*;

impl Client {
    /// One turn on OpenCode. The session is interrupted and archived behind the scenes.
    pub(super) fn run_opencode(&self, turn: &Turn) -> Result<(), String> {
        let id = &turn.id;
        let result = self.run_inner(turn);
        let pending = self.location.join(format!("{id}.pending"));
        let (result, archived) = if pending.exists() {
            finish_archive(result, || archive(&self.settings, id))
        } else {
            (result, false)
        };
        // Keep only app-owned pending records if final archive is uncertain.
        if archived {
            let _ = fs::remove_file(pending);
        }
        remove_pictures(&self.location, id);
        result
    }

    fn run_inner(&self, turn: &Turn) -> Result<(), String> {
        let id = &turn.id;
        let model = selected_model(&self.settings, &self.location)?;
        let pictures = self.freeze_pictures(turn, model.vision)?;
        let mut baseline = None;
        if turn.follow_up {
            let status = api(&self.settings, "get", &format!("/api/session/{id}"), None)
                .map_err(|e| format!("Cannot continue the OpenCode session: {e}"))?;
            baseline = idle_time(status.get("data").unwrap_or(&status));
        }
        let pending = self.location.join(format!("{id}.pending"));
        if !pending.exists() {
            render::write_private(
                &pending,
                &serde_json::to_vec(&json!({"id":id,"server":self.settings.server}))
                    .map_err(|e| e.to_string())?,
            )?;
        }
        if !turn.follow_up {
            let mut body = json!({
                "id":id,"title":"Crtalo request","agent":AGENT,
                "location":{"directory":self.location},
                "metadata":{"application":"crtalo","ephemeral":true},
                "permissions":permissions()
            });
            if let Some(model_ref) = self.settings.model_ref()? {
                body["model"] = model_ref;
            }
            api(&self.settings, "post", "/api/session", Some(&body))
                .map_err(|e| format!("Cannot create OpenCode session: {e}"))?;
        }
        if !self.is_active(turn) {
            if turn.follow_up {
                return Err("Cancelled".into());
            }
            let _ = interrupt(&self.settings, id);
            return Err("Cancelled".into());
        }
        let prompt = self.prompt(turn, &pictures)?;
        admit_and_archive(
            id,
            &prompt,
            || self.is_active(turn),
            |method, path, body| api(&self.settings, method, path, body),
        )?;
        wait_for_completion(
            || self.is_active(turn),
            || {
                let status = api(&self.settings, "get", &format!("/api/session/{id}"), None)?;
                let session = status.get("data").unwrap_or(&status);
                Ok(match outcome(session, baseline) {
                    Some("succeeded") => Some(Ok(())),
                    Some("interrupted") => Some(Err("AI request was interrupted".into())),
                    Some("failed") => {
                        let detail = api(
                            &self.settings,
                            "get",
                            &format!("/api/session/{id}/message?type=idle&limit=1&order=desc"),
                            None,
                        )
                        .ok()
                        .and_then(|v| {
                            v.pointer("/data/0/error/message")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        });
                        Some(Err(format!(
                            "OpenCode could not complete the request: {}",
                            detail.unwrap_or_else(|| "check model and MCP configuration".into())
                        )))
                    }
                    _ => None,
                })
            },
            || {
                let _ = interrupt(&self.settings, id);
            },
            |elapsed| {
                if let Ok(active) = self.server.active.lock()
                    && let Some(run) = active.get(id)
                {
                    let message = if run.control.is_paused() {
                        "Paused".to_owned()
                    } else {
                        format!("Working… {}s", elapsed.as_secs())
                    };
                    let _ = run.tx.send(Event::Progress {
                        session_id: id.clone(),
                        message,
                    });
                    wake(&run.waker);
                }
            },
            || turn.control.sleep(Duration::from_secs(2)),
            || turn.control.paused_for(),
            None,
        )
    }
}
