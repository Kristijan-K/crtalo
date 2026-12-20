//! The Share / Live session popover: link copying, access toggle, connected peers, and disconnect.
use super::{Palette, button, panel, scroll_body, small};
use crate::app::jobs::{PALETTE, PALETTE_SIZE};
use crate::app::{AppState, Popover};
use crate::collab::{AccessMode, PeerInfo, RemoteJobStatus};
use rune::{Color, El, col, el, row, text};

pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let pop_w = p.sp(336.0).max(280.0).min((w - 24.0).max(200.0));
    let mut card = col()
        .w_full()
        .padding(p.sp(14.0).max(10.0))
        .gap(p.sp(10.0).max(6.0));

    let is_host = s.is_collab_host();
    let owner = s.collab.is_owner();
    let heading = if owner {
        "LIVE VIA CRTALO SERVICE"
    } else if is_host {
        "LIVE SHARE"
    } else {
        "LIVE SESSION"
    };
    let subtitle = if owner {
        "Synced with the Crtalo service · closing this window leaves the room; guests stay"
    } else if is_host {
        if s.file.is_some() {
            "File stays saved on your PC · Zero-setup P2P"
        } else {
            "Hosted in your window · Zero-setup P2P"
        }
    } else if let Some(reason) = &s.collab.disconnected_reason {
        reason.as_str()
    } else {
        s.collab.transport.label()
    };

    card = card.child(
        col()
            .gap(2.0)
            .child(small(p, heading))
            .child(text(subtitle).font(p.font_label()).color(p.ink).wrap()),
    );

    if let Some(expiring) = s.expiring_link() {
        let id = expiring.id.clone();
        let line = format!(
            "{} · {}",
            expiring.expiry_text(crate::app::share_links::now_ms()),
            crate::app::share_links::date_text(expiring.expires_unix_ms)
        );
        card = card.child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(small(p, line).grow(1.0))
                .child(button(p, "Renew", true).key("share-renew").on_press(
                    move |s: &mut AppState| {
                        s.share_links_run(crate::app::share_links::LinkOp::Renew(id.clone()))
                    },
                )),
        );
    }

    if let Some(link) = s.collab.share_link() {
        let preview: String = if link.chars().count() > 34 {
            let head: String = link.chars().take(30).collect();
            format!("{head}…")
        } else {
            link.to_owned()
        };
        card = card.child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .px(8.0)
                        .py(6.0)
                        .radius(7.0)
                        .fill(p.wash)
                        .child(text(preview).font(p.font_label()).color(p.muted).truncate()),
                )
                .child(
                    button(p, "Copy link", true)
                        .key("share-copy-link")
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.copy_share_link(tx)),
                ),
        );
    } else if is_host {
        card = card.child(small(p, "Starting P2P endpoint…"));
    }

    if is_host || owner {
        let rw = s.collab.access == AccessMode::ReadWrite;
        card = card.child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(small(p, "Access").grow(1.0))
                .child(
                    button(p, "Can edit", rw)
                        .key("share-access-rw")
                        .on_press(|s: &mut AppState| s.set_collab_access(AccessMode::ReadWrite)),
                )
                .child(
                    button(p, "View only", !rw)
                        .key("share-access-ro")
                        .on_press(|s: &mut AppState| s.set_collab_access(AccessMode::ReadOnly)),
                ),
        );
    } else if let Some(reason) = s.collab.read_only_refusal() {
        card = card.child(small(p, reason).wrap());
    }

    if owner && let Some(link_row) = s.active_link() {
        let id = link_row.id.clone();
        if link_row.web_enabled {
            card = card.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(small(p, "Browser access").grow(1.0))
                    .child(
                        button(p, "Copy web link", true)
                            .key("share-web-copy")
                            .on_press(move |s: &mut AppState| {
                                s.share_links_run(crate::app::share_links::LinkOp::WebTicket(
                                    id.clone(),
                                ))
                            }),
                    ),
            );
            let can_edit = link_row.web_can_edit;
            let id2 = link_row.id.clone();
            let id2_ro = link_row.id.clone();
            card = card.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(small(p, "Browser guests").grow(1.0))
                    .child(
                        button(p, "Can edit", can_edit)
                            .key("share-web-rw")
                            .on_press(move |s: &mut AppState| {
                                s.share_links_run(crate::app::share_links::LinkOp::SetWebAccess {
                                    id: id2.clone(),
                                    can_edit: true,
                                })
                            }),
                    )
                    .child(
                        button(p, "View only", !can_edit)
                            .key("share-web-ro")
                            .on_press(move |s: &mut AppState| {
                                s.share_links_run(crate::app::share_links::LinkOp::SetWebAccess {
                                    id: id2_ro.clone(),
                                    can_edit: false,
                                })
                            }),
                    ),
            );
            let id3 = link_row.id.clone();
            let id3_off = link_row.id.clone();
            card = card.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        small(
                            p,
                            "Anyone with the web link can read this drawing in a browser.",
                        )
                        .grow(1.0)
                        .wrap(),
                    )
                    .child(button(p, "Rotate", false).key("share-web-rotate").on_press(
                        move |s: &mut AppState| {
                            s.share_links_run(crate::app::share_links::LinkOp::RotateWeb(
                                id3.clone(),
                            ))
                        },
                    ))
                    .child(button(p, "Turn off", false).key("share-web-off").on_press(
                        move |s: &mut AppState| {
                            s.share_links_run(crate::app::share_links::LinkOp::DisableWeb(
                                id3_off.clone(),
                            ))
                        },
                    )),
            );
            let id4 = link_row.id.clone();
            let tunnel_on = link_row.web_tunnel;
            let tunnel_label = if link_row.web_tunnel {
                format!("Published · {}", link_row.web_status)
            } else {
                "Publish via tunnel".to_owned()
            };
            card = card.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(small(p, tunnel_label).grow(1.0))
                    .child(
                        button(
                            p,
                            if link_row.web_tunnel {
                                "Unpublish"
                            } else {
                                "Publish"
                            },
                            false,
                        )
                        .key("share-web-tunnel")
                        .on_press(move |s: &mut AppState| {
                            s.share_links_run(crate::app::share_links::LinkOp::SetWebTunnel {
                                id: id4.clone(),
                                on: !tunnel_on,
                            })
                        }),
                    ),
            );
        } else {
            let id = link_row.id.clone();
            card = card.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(small(p, "Browser access").grow(1.0))
                    .child(
                        button(p, "Enable browser…", true)
                            .key("share-web-enable")
                            .on_press(move |s: &mut AppState| {
                                s.share_links_run(crate::app::share_links::LinkOp::EnableWeb {
                                    id: id.clone(),
                                    can_edit: false,
                                })
                            }),
                    ),
            );
        }
    }

    card = card.child(el().w_full().h(1.0).fill(p.border));
    card = card.child(small(p, format!("PARTICIPANTS ({})", s.people_count())));

    let mut peers_col = col().w_full().gap(6.0);
    for peer in s.room_people() {
        peers_col = peers_col.child(peer_row(s, peer, is_host || owner, p));
    }
    card = card.child(scroll_body("share-peers-scroll", peers_col).max_h((h * 0.32).max(110.0)));

    card = card.child(el().w_full().h(1.0).fill(p.border));
    let mut footer = row().w_full().gap(8.0).items_center();
    if is_host {
        footer = footer.child(
            button(p, "Stop sharing", false)
                .key("share-stop")
                .grow(1.0)
                .on_press(|s: &mut AppState| s.stop_collab()),
        );
    } else {
        footer = footer.child(
            button(p, "Save local copy…", false)
                .key("share-save-copy")
                .grow(1.0)
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.save_collab_copy(tx)),
        );
        // An ended session has nothing to disconnect from; its copy is the way on.
        if !s.collab.is_ended() && !owner {
            footer = footer.child(
                button(p, "Disconnect", false)
                    .key("share-disconnect")
                    .on_press(|s: &mut AppState| s.stop_collab()),
            );
        }
    }
    footer = footer.child(
        button(p, "Manage…", false)
            .key("share-manage")
            .on_press(|s: &mut AppState| s.open_live_connections()),
    );
    footer = footer.child(button(p, "Close", false).key("share-close").on_press(
        |s: &mut AppState| {
            if s.popover == Some(Popover::Share) {
                s.popover = None;
            }
        },
    ));
    card = card.child(footer);

    panel(p)
        .key("share-popover")
        .pin(None, Some(72.0), Some(20.0), None)
        .w(pop_w)
        .max_h((h - 96.0).max(160.0))
        .child(card)
}

fn peer_row(s: &AppState, peer: &PeerInfo, is_host_view: bool, p: &Palette) -> El {
    let hex = PALETTE[peer.color_index % PALETTE_SIZE];
    let colour = rune::color::hex(hex).unwrap_or(p.accent);
    let is_me = peer.id == s.collab.my_peer_id;
    let ai_running = s.collab.room_jobs.iter().any(|j| {
        j.peer_id == peer.id
            && matches!(j.status, RemoteJobStatus::Queued | RemoteJobStatus::Running)
    });
    let mut tags = Vec::new();
    if peer.is_host {
        tags.push("Host");
    }
    if is_me {
        tags.push("You");
    } else if !peer.is_host {
        tags.push(peer.transport.label());
    }
    if ai_running {
        tags.push("AI working");
    }
    // The owner's own row reads "<name> — Owner · You" and has no Kick: the owner cannot remove itself.
    let owner_me = is_me && s.collab.is_owner();
    let meta = if owner_me {
        String::new()
    } else {
        tags.join(" · ")
    };
    let name = if owner_me {
        format!("{} — Owner · You", peer.name)
    } else {
        peer.name.clone()
    };

    let mut line = row()
        .key(format!("share-peer-{}", peer.id))
        .w_full()
        .gap(8.0)
        .items_center()
        .child(el().w(9.0).h(9.0).radius(4.5).fill(colour))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(p.font_body()).color(p.ink).truncate())
                .child(small(p, meta).truncate()),
        );

    if is_host_view && !peer.is_host && !is_me {
        let pid = peer.id.clone();
        line = line.child(
            button(p, "Kick", false)
                .key(format!("share-kick-{}", peer.id))
                .on_press(move |s: &mut AppState| s.kick_collab_peer(&pid)),
        );
    }
    let _ = Color::TRANSPARENT;
    line
}
