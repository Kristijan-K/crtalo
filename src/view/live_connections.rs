//! The Share chooser, the persistent link form and File → Live connections (docs/next/persistent-share-links.md,
//! section 9). The state and the link operations are in app/share_links.rs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::share_links::{LinkOp, LinkRow, date_text, last_used_text, now_ms};
use crate::app::{AppState, Modal};
use crate::collab::links::Lifetime;
use rune::{Color, El, col, el, row, text};

/// The overlay for the three link dialogs: a shade, and the card centred over it.
pub(super) fn dialog(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let card = match s.modal {
        Modal::ShareChoice => chooser(w, p),
        Modal::PersistentLink => persistent_form(s, w, p),
        _ => live_connections(s, w, h, p),
    };
    col()
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(
            el().key("modal-shade")
                .absolute(0.0, 0.0)
                .size(w, h)
                .fill(Color::BLACK.alpha(0.30))
                .on_press(|_: &mut AppState| {}),
        )
        .child(centred(w, h, card))
}

/// A button that queues one link op when pressed.
fn op_button(p: &Palette, label: &str, key: String, active: bool, op: LinkOp) -> El {
    button(p, label, active)
        .key(key)
        .on_press(move |s: &mut AppState| s.share_links_run(op.clone()))
}

fn chooser(w: f32, p: &Palette) -> El {
    let width = 460.0_f32.min(w - 32.0);
    panel(p)
        .key("share-choice")
        .w(width)
        .padding(18.0)
        .gap(12.0)
        .child(small(p, "SHARE THIS DRAWING LIVE"))
        .child(title(p, "How should people join?"))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(button(p, "Quick link", false).key("share-choice-quick").on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                    s.modal = Modal::None;
                    s.start_quick_share(tx);
                }))
                .child(small(p, "This window only. A new link each time; it ends when you stop sharing or close the window.").wrap()),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(button(p, "Persistent link…", true).key("share-choice-persistent").on_press(|s: &mut AppState| s.open_persistent_form()))
                .child(small(p, "Works while the Crtalo service runs, even with no window open. It expires in 30 days unless you renew it.").wrap()),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(button(p, "Web browser link…", false).key("share-choice-web").on_press(|s: &mut AppState| s.open_web_link_form()))
                .child(small(p, "A view-only link anyone can open in a browser, kept by the Crtalo service. Stays on this computer until you choose Publish.").wrap()),
        )
        .child(
            row().w_full().child(el().grow(1.0)).child(
                button(p, "Cancel", false)
                    .key("share-choice-cancel")
                    .on_press(|s: &mut AppState| s.modal = Modal::None),
            ),
        )
}

fn persistent_form(s: &AppState, w: f32, p: &Palette) -> El {
    let width = 480.0_f32.min(w - 32.0);
    let links = &s.share_links;
    let (eyebrow, heading, create_label) = if links.enable_web {
        (
            "WEB BROWSER LINK",
            "New web browser link",
            "Create and copy web link",
        )
    } else {
        (
            "PERSISTENT LINK",
            "New persistent link",
            "Create and copy link",
        )
    };
    let mut card = panel(p)
        .key("share-link-form")
        .w(width)
        .padding(18.0)
        .gap(10.0)
        .child(small(p, eyebrow))
        .child(title(p, heading))
        .child(
            super::single_line_input(p, &links.label, "share-link-label", "Name")
                .on_edit(|s: &mut AppState| &mut s.share_links.label)
                .w_full()
                .h(36.0)
                .padding(8.0)
                .radius(6.0)
                .fill(p.wash),
        );
    card = card.child(small(p, "Access")).child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                button(p, "Can edit", !links.view_only)
                    .key("share-link-rw")
                    .on_press(|s: &mut AppState| s.share_links.view_only = false),
            )
            .child(
                button(p, "View only", links.view_only)
                    .key("share-link-ro")
                    .on_press(|s: &mut AppState| s.share_links.view_only = true),
            ),
    );
    card = card.child(small(p, "Expires unless renewed")).child(
        row()
            .w_full()
            .gap(6.0)
            .child(lifetime_button(
                p,
                "1 day",
                Lifetime::OneDay,
                links.lifetime,
            ))
            .child(lifetime_button(
                p,
                "7 days",
                Lifetime::SevenDays,
                links.lifetime,
            ))
            .child(lifetime_button(
                p,
                "30 days",
                Lifetime::ThirtyDays,
                links.lifetime,
            )),
    );
    card = card
        .child(small(p, "Guests at most"))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .children([4u32, 8, 16, 32].into_iter().map(|n| {
                    button(p, n.to_string(), links.max_guests == n)
                        .key(format!("share-guests-{n}"))
                        .on_press(move |s: &mut AppState| s.share_links.max_guests = n)
                })),
        );
    card = card
        .child(small(p, "Browser access"))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    button(p, "Off", !links.enable_web)
                        .key("share-link-web-off")
                        .on_press(|s: &mut AppState| s.share_links.enable_web = false),
                )
                .child(
                    button(p, "On (view only)", links.enable_web)
                        .key("share-link-web-on")
                        .on_press(|s: &mut AppState| s.share_links.enable_web = true),
                ),
        );
    if links.enable_web {
        card = card.child(
            small(
                p,
                "Browser guests are always view-only. The link stays on this computer until you choose Publish in the Share popover.",
            )
            .wrap(),
        );
    }
    if let Some(error) = &links.error {
        card = card.child(text(error.clone()).font(p.font_label()).color(p.ink).wrap());
    }
    if let Some(installed) = links.service_need {
        let (label, key, install) = if installed {
            ("Start service", "share-service-start", false)
        } else {
            (
                "Install and start the Crtalo service",
                "share-service-install",
                true,
            )
        };
        card = card.child(
            col()
                .w_full()
                .gap(6.0)
                .padding(10.0)
                .radius(8.0)
                .fill(p.wash)
                .child(
                    text("Persistent links need the Crtalo service: it starts at login and serves the link with no window open. Nothing is created until it runs.")
                        .font(p.font_label())
                        .color(p.ink)
                        .wrap(),
                )
                .child(button(p, label, true).key(key).on_press(move |s: &mut AppState| s.share_links_service(install))),
        );
    }
    card.child(
        row()
            .w_full()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(
                button(p, "Cancel", false)
                    .key("share-link-cancel")
                    .on_press(|s: &mut AppState| s.modal = Modal::None),
            )
            .child(
                button(p, create_label, true)
                    .key("share-link-create")
                    .on_press(|s: &mut AppState| s.create_persistent_link()),
            ),
    )
}

fn lifetime_button(p: &Palette, label: &str, lifetime: Lifetime, current: Lifetime) -> El {
    button(p, label, lifetime == current)
        .key(format!("share-life-{}", lifetime.days()))
        .on_press(move |s: &mut AppState| s.share_links.lifetime = lifetime)
}

fn live_connections(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 680.0_f32.min(w - 32.0).max(320.0);
    let now = now_ms();
    let links = &s.share_links;
    let allowed = s.settings.persistent_links;
    let mut body = col().w_full().gap(10.0);
    body = body
        .child(small(p, "FILE → LIVE CONNECTIONS"))
        .child(title(p, "Live connections"));
    if let Some(error) = &links.error {
        body = body.child(text(error.clone()).font(p.font_label()).color(p.ink).wrap());
    } else if let Some(message) = &links.message {
        body = body.child(small(p, message.clone()).wrap());
    }
    if s.collab.is_host() {
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    small(
                        p,
                        format!("This window's quick link · {} connected", s.people_count()),
                    )
                    .grow(1.0),
                )
                .child(
                    button(p, "Stop sharing", false)
                        .key("live-quick-stop")
                        .on_press(|s: &mut AppState| s.stop_collab()),
                ),
        );
    }
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(small(p, "Allow persistent links").grow(1.0))
            .child(
                button(p, if allowed { "On" } else { "Off" }, allowed)
                    .key("live-allow")
                    .on_press(move |s: &mut AppState| s.set_persistent_links_allowed(!allowed)),
            )
            .child(
                button(p, "Stop all", false)
                    .key("live-stop-all")
                    .on_press(|s: &mut AppState| s.share_links_run(LinkOp::StopAll)),
            ),
    );
    body = body.child(
        small(
            p,
            "Anyone with one of these links can reach this computer while the Crtalo service runs.",
        )
        .wrap(),
    );
    if links.listed && !links.online {
        let (label, key, install) = if links.service_need == Some(true) {
            ("Start service", "live-start-service", false)
        } else {
            (
                "Install and start the Crtalo service",
                "live-install-service",
                true,
            )
        };
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(small(p, "Service offline: the Crtalo service is not running. Links can still be paused, renewed or revoked here.").wrap().grow(1.0))
                .child(button(p, label, true).key(key).on_press(move |s: &mut AppState| s.share_links_service(install))),
        );
    }
    let mut list = col().w_full().gap(8.0);
    if links.listed && links.rows.is_empty() {
        list = list.child(super::muted_wrap(
            p,
            "No persistent links yet. Use Share → Persistent link to make one.",
        ));
    }
    for r in &links.rows {
        list = list.child(link_card(s, r, now, links.online, p));
    }
    body = body.child(scroll_body("live-links-scroll", list).max_h((h * 0.55).max(180.0)));
    body = body.child(
        row().w_full().child(el().grow(1.0)).child(
            button(p, "Close", false)
                .key("live-close")
                .on_press(|s: &mut AppState| s.modal = Modal::None),
        ),
    );
    panel(p)
        .key("live-connections")
        .w(width)
        .max_h((h - 48.0).max(200.0))
        .padding(18.0)
        .child(body)
}

fn link_card(s: &AppState, r: &LinkRow, now: u64, online: bool, p: &Palette) -> El {
    let id = r.id.clone();
    let links = &s.share_links;
    let state = r.state_text(online);
    let muted_state = r.paused() || !online;
    let renew_now = r.expiring_soon(now) || r.status == "expired";
    let now_open = links.expanded.contains(&format!("now:{id}"));
    let log_open = links.expanded.contains(&format!("log:{id}"));
    let drawing = std::path::PathBuf::from(&r.drawing);
    let merge_drawing = drawing.clone();

    let mut card = col()
        .key(format!("live-row-{id}"))
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(8.0)
        .fill(p.wash);
    card = card.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        row()
                            .key(format!("live-open-{id}"))
                            .w_full()
                            .on_press(move |s: &mut AppState| {
                                s.modal = Modal::None;
                                s.files_open(drawing.clone());
                            })
                            .child(
                                text(if r.label.is_empty() {
                                    "Untitled link".to_owned()
                                } else {
                                    r.label.clone()
                                })
                                .font(p.font_body())
                                .color(p.ink)
                                .truncate(),
                            ),
                    )
                    .child(small(p, r.drawing_name.clone()).truncate()),
            )
            .child(text(state).font(p.font_label()).color(if muted_state {
                p.muted
            } else {
                p.ink
            })),
    );
    card = card.child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(small(p, "Access").grow(1.0))
            .child(op_button(
                p,
                "Can edit",
                format!("live-access-rw-{id}"),
                !r.view_only,
                LinkOp::SetAccess {
                    id: id.clone(),
                    view_only: false,
                },
            ))
            .child(op_button(
                p,
                "View only",
                format!("live-access-ro-{id}"),
                r.view_only,
                LinkOp::SetAccess {
                    id: id.clone(),
                    view_only: true,
                },
            )),
    );
    let now_key = format!("now:{id}");
    card = card.child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(
                button(p, format!("Now: {}", r.participants.len()), now_open)
                    .key(format!("live-now-{id}"))
                    .on_press(move |s: &mut AppState| s.toggle_link_part(now_key.clone())),
            )
            .child(
                small(
                    p,
                    format!("Last used: {}", last_used_text(r.last_join_unix_ms)),
                )
                .grow(1.0)
                .truncate(),
            )
            .child(
                button(p, "Join log", log_open)
                    .key(format!("live-log-{id}"))
                    .on_press({
                        let key = format!("log:{id}");
                        move |s: &mut AppState| s.toggle_link_part(key.clone())
                    }),
            ),
    );
    if now_open {
        if r.participants.is_empty() {
            card = card.child(small(p, "Nobody is connected right now."));
        }
        for peer in &r.participants {
            let name = if peer.name.is_empty() {
                "Guest".to_owned()
            } else {
                peer.name.clone()
            };
            let meta = if peer.owner {
                format!("Owner · {}", peer.transport)
            } else {
                peer.transport.clone()
            };
            let mut line = row().w_full().gap(8.0).items_center().child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(name).font(p.font_body()).color(p.ink).truncate())
                    .child(small(p, meta).truncate()),
            );
            if !peer.owner {
                line = line.child(op_button(
                    p,
                    "Kick",
                    format!("live-kick-{id}-{}", peer.id),
                    false,
                    LinkOp::Kick {
                        id: id.clone(),
                        peer: peer.id.clone(),
                    },
                ));
            }
            card = card.child(line);
        }
    }
    if log_open {
        let lines = links.logs.get(&id).cloned().unwrap_or_default();
        if lines.is_empty() {
            card = card.child(small(p, "Nobody has joined this link yet."));
        }
        for line in lines.iter().rev().take(20) {
            card = card.child(small(p, format_log_line(line)).wrap());
        }
    }
    let expiry = format!("{} · {}", r.expiry_text(now), date_text(r.expires_unix_ms));
    card = card.child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(small(p, expiry).grow(1.0).truncate())
            .child(op_button(
                p,
                "Renew",
                format!("live-renew-{id}"),
                renew_now,
                LinkOp::Renew(id.clone()),
            )),
    );
    card = card.child(
        row()
            .w_full()
            .gap(6.0)
            .child(op_button(
                p,
                "Copy link",
                format!("live-copy-{id}"),
                false,
                LinkOp::Ticket(id.clone()),
            ))
            .child(
                button(p, "Merge a copy…", false)
                    .key(format!("live-merge-{id}"))
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                        s.merge_a_copy_into_link(tx, merge_drawing.clone())
                    }),
            )
            .child(if r.paused() {
                op_button(
                    p,
                    "Resume",
                    format!("live-resume-{id}"),
                    false,
                    LinkOp::Resume(id.clone()),
                )
            } else {
                op_button(
                    p,
                    "Pause",
                    format!("live-pause-{id}"),
                    false,
                    LinkOp::Pause(id.clone()),
                )
            })
            .child(op_button(
                p,
                "Rotate",
                format!("live-rotate-{id}"),
                false,
                LinkOp::Rotate(id.clone()),
            ))
            .child(
                button(p, "Revoke", false)
                    .key(format!("live-revoke-{id}"))
                    .on_press({
                        let id = id.clone();
                        move |s: &mut AppState| s.share_links.confirm_revoke = Some(id.clone())
                    }),
            ),
    );
    if links.confirm_revoke.as_deref() == Some(id.as_str()) {
        card = card.child(
            col()
                .w_full()
                .gap(6.0)
                .child(text("Revoke this link? Connected guests are disconnected, the link stops working for good, and its join log is deleted.").font(p.font_label()).color(p.ink).wrap())
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .child(el().grow(1.0))
                        .child(button(p, "Keep link", false).key("live-revoke-keep").on_press(|s: &mut AppState| s.share_links.confirm_revoke = None))
                        .child(op_button(p, "Revoke", format!("live-revoke-confirm-{id}"), true, LinkOp::Revoke(id.clone()))),
                ),
        );
    }
    card
}

/// One join-log line (time, name, endpoint, transport) as a short sentence for the dialog.
fn format_log_line(line: &str) -> String {
    let fields: Vec<&str> = line.split('\t').collect();
    let when = fields
        .first()
        .and_then(|ms| ms.parse::<u64>().ok())
        .map_or_else(|| "?".to_owned(), |ms| last_used_text(Some(ms)));
    let name = fields.get(1).copied().unwrap_or("Guest");
    let transport = fields.get(3).copied().unwrap_or("");
    format!("{when} · {name} · {transport}")
}

/// The notice across the top of the window while a linked drawing waits for the Crtalo service.
pub(super) fn banner(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if !matches!(
        s.share_links.watch.phase,
        crate::app::share_links::Phase::Offline(_)
    ) {
        return None;
    }
    let width = 560.0_f32.min(w - 32.0).max(240.0);
    Some(
        panel(p)
            .key("persistent-offline-banner")
            .absolute(((w - width) / 2.0).max(8.0), 64.0)
            .w(width)
            .padding(10.0)
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .child(
                        text("Persistent link offline: the Crtalo service is not running")
                            .font(p.font_label())
                            .color(p.ink)
                            .wrap()
                            .grow(1.0),
                    )
                    .child(
                        button(p, "Start service", true)
                            .key("persistent-start-service")
                            .on_press(|s: &mut AppState| s.share_links_service(false)),
                    ),
            ),
    )
}
