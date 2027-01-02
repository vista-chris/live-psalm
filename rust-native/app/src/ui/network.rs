//! Phase 5 Network screen: server controls, display credentials, connected
//! clients, NDI runtime/source state and remote-control endpoint summary.
//! Every value comes from `BroadcastCore`'s native network/media engines.

use broadcast_core::media::{NdiBandwidth, NdiColorFormat, NdiReceiveConfig};
use broadcast_core::network::{ClientKind, NetworkConfig, PROTOCOL, PROTOCOL_VERSION};
use gpui::{AnyElement, ClipboardItem, Context, div, prelude::*, px, rgb};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::theme as t;

/// Shared full network/NDI panel stack used by both the Network workspace and
/// the Settings → NDI and network tab. The caller owns scrolling/padding.
pub fn render_panels(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_4))
        .w_full()
        .child(status_strip(app))
        .child(server_panel(app, cx))
        .child(credentials_panel(app, cx))
        .child(clients_panel(app, cx))
        .child(audit_panel(app))
        .child(ndi_panel(app, cx))
        .child(capabilities_panel(app, cx))
        .into_any_element()
}

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    div()
        .id("network-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_4))
                .p(px(t::GAP_4))
                .w_full()
                .child(render_panels(app, cx)),
        )
        .into_any_element()
}

fn update_config(
    app: &mut BroadcastApp,
    update: impl FnOnce(&mut NetworkConfig),
) -> Result<(), String> {
    let mut config = app.core.network_config();
    update(&mut config);
    app.core.set_network_config(config)?;
    app.persist_network_settings();
    Ok(())
}

fn config_input(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: String,
    placeholder: &str,
    apply: fn(&mut NetworkConfig, &str) -> Result<(), String>,
) -> AnyElement {
    forms::text_field(
        app,
        cx,
        id,
        label,
        &value,
        placeholder,
        move |app, input| {
            if !app.core.network_snapshot().running {
                let mut config = app.core.network_config();
                if apply(&mut config, input).is_ok()
                    && app.core.set_network_config(config).is_ok()
                {
                    app.persist_network_settings();
                }
            }
        },
        move |app, input, _| {
            let mut config = app.core.network_config();
            apply(&mut config, input)?;
            app.core.set_network_config(config)?;
            app.persist_network_settings();
            Ok(())
        },
    )
}

fn row2(left: AnyElement, right: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(t::GAP_3))
        .w_full()
        .child(div().flex_1().min_w_0().child(left))
        .child(div().flex_1().min_w_0().child(right))
        .into_any_element()
}

fn status_strip(app: &mut BroadcastApp) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .flex_wrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(components::badge(
                    if snapshot.running {
                        "Server running"
                    } else {
                        "Server stopped"
                    },
                    if snapshot.running {
                        Tone::Success
                    } else {
                        Tone::Neutral
                    },
                ))
                .child(
                    div()
                        .text_size(px(t::TEXT_SM))
                        .text_color(rgb(t::fg()))
                        .child(format!(
                            "{} · {} active client{} · {}",
                            snapshot.listening_addr.clone().unwrap_or_else(|| format!(
                                "{}:{}",
                                snapshot.bind_address, snapshot.port
                            )),
                            snapshot.active_clients,
                            if snapshot.active_clients == 1 {
                                ""
                            } else {
                                "s"
                            },
                            PROTOCOL
                        )),
                ),
        )
        .child(components::meta(format!("Protocol v{PROTOCOL_VERSION}")))
        .into_any_element()
}

fn server_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    let config = app.core.network_config();
    let running = snapshot.running;
    let bind_input = config_input(
        app,
        cx,
        "net-bind",
        "Bind address",
        config.bind_address.clone(),
        "0.0.0.0",
        |config, value| {
            let value = value.trim();
            value
                .parse::<std::net::IpAddr>()
                .map_err(|_| "Enter an IP address such as 0.0.0.0 or 127.0.0.1.".to_string())?;
            config.bind_address = value.to_string();
            Ok(())
        },
    );
    let port_input = config_input(
        app,
        cx,
        "net-port",
        "Port",
        config.port.to_string(),
        "8080",
        |config, value| {
            let port: u16 = value
                .trim()
                .parse()
                .map_err(|_| "Port must be a number from 1 to 65535.".to_string())?;
            if port == 0 {
                return Err("Port must be between 1 and 65535.".to_string());
            }
            config.port = port;
            Ok(())
        },
    );
    let led_w = config_input(
        app,
        cx,
        "net-led-width",
        "LED width (px)",
        config.led_width.to_string(),
        "1920",
        |config, value| {
            config.led_width = value
                .trim()
                .parse::<u32>()
                .map_err(|_| "LED width must be a whole number.".to_string())?;
            Ok(())
        },
    );
    let led_h = config_input(
        app,
        cx,
        "net-led-height",
        "LED height (px)",
        config.led_height.to_string(),
        "1080",
        |config, value| {
            config.led_height = value
                .trim()
                .parse::<u32>()
                .map_err(|_| "LED height must be a whole number.".to_string())?;
            Ok(())
        },
    );
    let max_clients = config_input(
        app,
        cx,
        "net-max-clients",
        "Max clients",
        config.max_clients.to_string(),
        "64",
        |config, value| {
            let clients: usize = value
                .trim()
                .parse()
                .map_err(|_| "Max clients must be a whole number from 1 to 1024.".to_string())?;
            if !(1..=1024).contains(&clients) {
                return Err("Max clients must be between 1 and 1024.".to_string());
            }
            config.max_clients = clients;
            Ok(())
        },
    );
    let rate_limit = config_input(
        app,
        cx,
        "net-rate-limit",
        "Requests per minute / IP",
        config.rate_limit_per_min.to_string(),
        "240",
        |config, value| {
            let rate: u32 = value
                .trim()
                .parse()
                .map_err(|_| "Rate limit must be a whole number.".to_string())?;
            if !(10..=10_000).contains(&rate) {
                return Err("Rate limit must be between 10 and 10000 requests per minute.".to_string());
            }
            config.rate_limit_per_min = rate;
            Ok(())
        },
    );
    let public_url = config_input(
        app,
        cx,
        "net-public-url",
        "Public HTTPS base URL (TLS proxy)",
        config.public_url.clone().unwrap_or_default(),
        "https://broadcast.example.com",
        |config, value| {
            let value = value.trim();
            if value.is_empty() {
                config.public_url = None;
            } else if value.starts_with("https://") {
                config.public_url = Some(value.trim_end_matches('/').to_string());
            } else {
                return Err("Public URL must start with https:// (TLS terminator).".to_string());
            }
            Ok(())
        },
    );
    let discovery_switch = forms::switch_field(
        cx,
        "net-discovery",
        "Advertise via mDNS/DNS-SD",
        config.discovery_enabled,
        Some(
            "Advertises _livepsalm._tcp.local without credentials; manual address entry always works.",
        ),
        |app, on| {
            if let Err(error) = update_config(app, |config| config.discovery_enabled = on) {
                app.set_error(error);
            }
        },
    );
    let tls_switch = forms::switch_field(
        cx,
        "net-tls-proxy",
        "Deployed behind a TLS reverse proxy",
        config.tls_terminated,
        Some("Internet delivery uses TLS termination (Caddy/nginx) with bearer authentication."),
        |app, on| {
            if let Err(error) = update_config(app, |config| config.tls_terminated = on) {
                app.set_error(error);
            }
        },
    );
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_3))
        .w_full()
        .child(row2(bind_input, port_input))
        .child(row2(led_w, led_h))
        .child(row2(max_clients, rate_limit))
        .child(public_url)
        .child(row2(discovery_switch, tls_switch))
        .child(components::divider())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(components::meta(if running {
                            format!(
                                "Uptime {} · {} connection{}, {} bytes sent · {} frame{} · {} dropped · {} encoded JPEG",
                                format_duration_ms(snapshot.uptime_ms),
                                snapshot.total_connections,
                                if snapshot.total_connections == 1 { "" } else { "s" },
                                snapshot.total_bytes_sent,
                                snapshot.total_frames_sent,
                                if snapshot.total_frames_sent == 1 { "" } else { "s" },
                                snapshot.total_frames_dropped,
                                snapshot.encoded_frames
                            )
                        } else {
                            "Configure the listening address and start the server. Display pages use the active Programme compositor output.".into()
                        }))
                        .child(components::meta(format!(
                            "Discovery: {} · Service: {}",
                            snapshot.discovery_status, snapshot.discovery_service
                        ))),
                )
                .child(if running {
                    components::btn(
                        "net-stop",
                        "Stop server",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| {
                            let now = this.now();
                            this.core.stop_network_server(now);
                            this.set_ok("Network server stopped.");
                            cx.notify();
                        }),
                    )
                } else {
                    components::btn(
                        "net-start",
                        "Start server",
                        BtnKind::Primary,
                        cx.listener(|this, _, _, cx| {
                            this.commit_edit(cx);
                            let now = this.now();
                            let mut config = this.core.network_config();
                            config.bind_address = config.bind_address.trim().to_string();
                            match this.core.set_network_config(config) {
                                Ok(()) => {
                                    this.persist_network_settings();
                                    match this.core.start_network_server(now) {
                                        Ok(()) => this.set_ok("Network server started."),
                                        Err(error) => this.set_error(error),
                                    }
                                }
                                Err(error) => this.set_error(error),
                            }
                            cx.notify();
                        }),
                    )
                }),
        );
    for error in snapshot.errors.iter().rev().take(4) {
        body = body.child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::warning()))
                .child(error.clone()),
        );
    }
    components::panel("Network server", None, body.into_any_element())
}

fn format_duration_ms(ms: u64) -> String {
    let seconds = ms / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if hours > 0 {
        format!("{hours}h {:02}m {:02}s", minutes % 60, seconds % 60)
    } else if minutes > 0 {
        format!("{minutes}m {:02}s", seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

fn copy_link(cx: &mut Context<BroadcastApp>, value: String, label: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(value));
    let _ = label;
}

fn credentials_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    let links = app.core.network_links();
    let show_links = app.network_show_links;
    let now = app.now();
    let generated_buttons = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .flex_wrap()
        .children(
            ClientKind::ALL
                .iter()
                .map(|role| {
                    let role = *role;
                    components::btn(
                        format!("net-gen-{}", role.id()),
                        format!("Generate {}", role.id()),
                        BtnKind::Secondary,
                        cx.listener(move |this, _, _, cx| {
                            let now = this.now();
                            match this.core.generate_network_token(
                                role,
                                role.label(),
                                24 * 60 * 60 * 1000,
                                now,
                            ) {
                                Ok(_) => {
                                    this.network_show_links = true;
                                    this.set_ok(format!(
                                        "Generated new {} credential.",
                                        role.label()
                                    ));
                                }
                                Err(error) => this.set_error(error),
                            }
                            cx.notify();
                        }),
                    )
                })
                .collect::<Vec<_>>(),
        );
    let links_switch = forms::switch_field(
        cx,
        "net-show-links",
        "Show display links and operator token",
        show_links,
        None,
        |app, on| app.network_show_links = on,
    );
    let mut body = div().flex().flex_col().gap(px(t::GAP_3)).w_full().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .flex_wrap()
            .child(generated_buttons)
            .child(links_switch),
    );
    if show_links {
        if let Some(links) = links {
            let mut link_col = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .w_full()
                .p(px(t::GAP_2))
                .rounded(px(4.))
                .bg(rgb(t::card_raised()))
                .child(components::meta(format!(
                    "Base URL: {} · token belongs in the URL #fragment; clients send it as Authorization: Bearer",
                    links.base_url
                )));
            for (label, value) in [
                ("Audience", links.audience.clone()),
                ("Stage", links.stage.clone()),
                ("LED", links.led.clone()),
            ] {
                let value_for_copy = value.clone();
                link_col = link_col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(t::TEXT_XS))
                                .text_color(rgb(t::fg()))
                                .child(format!("{label}: {value}")),
                        )
                        .child(components::btn(
                            format!("net-copy-{label}"),
                            "Copy",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                copy_link(cx, value_for_copy.clone(), label);
                                this.set_ok(format!("Copied {label} display link."));
                                cx.notify();
                            }),
                        )),
                );
            }
            let operator_token = links.operator_token.clone();
            link_col = link_col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(t::TEXT_XS))
                            .text_color(rgb(t::fg()))
                            .child(format!("Operator bearer token: {operator_token}")),
                    )
                    .child(components::btn(
                        "net-copy-operator",
                        "Copy",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            copy_link(cx, operator_token.clone(), "operator token");
                            this.set_ok("Copied operator bearer token.");
                            cx.notify();
                        }),
                    )),
            );
            body = body.child(link_col);
        }
    }
    body = body.child(components::meta(format!(
        "{} active credential{} · scoped display tokens are read-only; operator tokens can issue remote commands. Credentials persist in the owner-only local vault (0600) across restarts and values are never included in diagnostics or logs.",
        snapshot.tokens.len(),
        if snapshot.tokens.len() == 1 { "" } else { "s" }
    )));
    for token in &snapshot.tokens {
        let remaining_min = token.expires_at_ms.saturating_sub(now) / 60_000;
        let id = token.id;
        let role = token.role;
        let label = token.label.clone();
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(rgb(t::card_raised()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(if token.label.eq_ignore_ascii_case(token.role.label()) {
                                    format!("{} · ••••{}", token.role.label(), token.last4)
                                } else {
                                    format!(
                                        "{} · {} · ••••{}",
                                        token.role.label(),
                                        token.label,
                                        token.last4
                                    )
                                }),
                        )
                        .child(components::meta(format!(
                            "Expires in {remaining_min} min · id {}",
                            token.id
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(components::btn(
                            format!("net-rotate-{id}"),
                            "Rotate",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                let now = this.now();
                                match this.core.rotate_network_token(
                                    role,
                                    &label,
                                    24 * 60 * 60 * 1000,
                                    now,
                                ) {
                                    Ok(_) => {
                                        this.network_show_links = true;
                                        this.set_ok(format!("Rotated {} credential.", role.label()));
                                    }
                                    Err(error) => this.set_error(error),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            format!("net-revoke-{id}"),
                            "Revoke",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                let now = this.now();
                                if this.core.revoke_network_token(id, now) {
                                    this.set_ok("Credential revoked.");
                                } else {
                                    this.set_error("That credential was already revoked.");
                                }
                                cx.notify();
                            }),
                        )),
                ),
        );
    }
    components::panel(
        "Display & operator credentials",
        None,
        body.into_any_element(),
    )
}

fn clients_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    let mut body = div().flex().flex_col().gap(px(6.)).w_full();
    if snapshot.clients.is_empty() {
        body = body.child(components::meta(
            "No connected display clients. Audience/LED use MJPEG streams; Stage uses the SSE state layout.",
        ));
    }
    for client in &snapshot.clients {
        let id = client.id;
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .px(px(8.))
                .py(px(7.))
                .rounded(px(4.))
                .bg(rgb(t::card_raised()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(components::badge(
                                    client.kind.id(),
                                    match client.kind {
                                        ClientKind::Audience => Tone::Preview,
                                        ClientKind::Stage => Tone::Warning,
                                        ClientKind::Led => Tone::Success,
                                        ClientKind::Operator => Tone::Live,
                                    },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(t::TEXT_SM))
                                        .text_color(rgb(t::fg()))
                                        .child(format!(
                                            "#{} {} · {} · {}",
                                            client.id, client.remote_addr, client.transport, client.status
                                        )),
                                ),
                        )
                        .child(components::meta(format!(
                            "{} sent · {} dropped · {:.0} KB · latency {:.0} ms · {:.1} fps · queue {:.0}% · {}",
                            client.frames_sent,
                            client.frames_dropped,
                            client.bytes_sent as f32 / 1024.0,
                            client.delivery_latency_ms,
                            client.frame_rate,
                            client.queue_pressure * 100.0,
                            client.path
                        ))),
                )
                .child(components::btn(
                    format!("net-disconnect-{id}"),
                    "Disconnect",
                    BtnKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let now = this.now();
                        this.core.disconnect_network_client(id, now);
                        cx.notify();
                    }),
                )),
        );
    }
    components::panel(
        "Connected clients",
        Some(components::meta(format!(
            "{} active",
            snapshot.active_clients
        ))),
        body.into_any_element(),
    )
}

fn audit_panel(app: &mut BroadcastApp) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .w_full()
        .child(components::meta(format!(
            "{} audit entr{} (latest 20 shown) · token values never recorded",
            snapshot.audit.len(),
            if snapshot.audit.len() == 1 { "y" } else { "ies" }
        )));
    if snapshot.audit.is_empty() {
        body = body.child(components::meta(
            "No remote commands, credential changes or display connections yet.",
        ));
    }
    for entry in snapshot.audit.iter().rev().take(20) {
        let total_seconds = (entry.timestamp_ms / 1000) % 86_400;
        let time = format!(
            "{:02}:{:02}:{:02}Z",
            total_seconds / 3600,
            (total_seconds % 3600) / 60,
            total_seconds % 60
        );
        let role = entry
            .role
            .map(|role| role.id().to_owned())
            .unwrap_or_else(|| "anonymous".into());
        body = body.child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .px(px(8.))
                .py(px(5.))
                .rounded(px(4.))
                .bg(rgb(t::card_raised()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_2XS))
                                .font_weight(t::WEIGHT_MEDIUM)
                                .text_color(rgb(t::fg()))
                                .child(format!("{} · {}", entry.action, entry.outcome)),
                        )
                        .child(components::meta(format!(
                            "{} · {} · {}",
                            entry.remote_addr, role, entry.detail
                        ))),
                )
                .child(components::meta(time)),
        );
    }
    components::panel(
        "Credential & remote audit",
        None,
        body.into_any_element(),
    )
}

fn ndi_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let snapshot = app.core.network_snapshot();
    let ndi = snapshot.ndi;
    let config = app.core.ndi_receive_config().clone();
    let bandwidth = forms::select_field(
        app,
        cx,
        "ndi-bandwidth",
        "Receive bandwidth",
        config.bandwidth.label().to_string(),
        NdiBandwidth::ALL
            .iter()
            .map(|value| (value.label().to_string(), *value))
            .collect(),
        config.bandwidth,
        |app, value| {
            let mut config = app.core.ndi_receive_config().clone();
            config.bandwidth = value;
            let now = app.now();
            if app.core.set_ndi_receive_config(config, now) {
                app.persist_ndi_settings();
            }
        },
    );
    let color_format = forms::select_field(
        app,
        cx,
        "ndi-color-format",
        "Pixel format",
        config.color_format.label().to_string(),
        NdiColorFormat::ALL
            .iter()
            .map(|value| (value.label().to_string(), *value))
            .collect(),
        config.color_format,
        |app, value| {
            let mut config = app.core.ndi_receive_config().clone();
            config.color_format = value;
            let now = app.now();
            if app.core.set_ndi_receive_config(config, now) {
                app.persist_ndi_settings();
            }
        },
    );
    let audio_switch = forms::switch_field(
        cx,
        "ndi-audio-enabled",
        "Receive NDI audio",
        config.audio_enabled,
        Some("Route NDI audio into the authoritative Programme mixer."),
        |app, on| {
            let mut config: NdiReceiveConfig = app.core.ndi_receive_config().clone();
            config.audio_enabled = on;
            let now = app.now();
            if app.core.set_ndi_receive_config(config, now) {
                app.persist_ndi_settings();
            }
        },
    );
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(t::GAP_2))
        .w_full()
        .child(row2(bandwidth, color_format))
        .child(audio_switch)
        .child(components::divider())
        .child(components::kv(
            "Runtime",
            ndi.runtime.clone().unwrap_or_else(|| {
                "Not found (install NDI 6 runtime or set NDI_RUNTIME_DIR)".into()
            }),
        ));
    if let Some(error) = &ndi.error {
        body = body.child(
            div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::warning()))
                .child(error.clone()),
        );
    }
    body = body.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t::GAP_2))
            .flex_wrap()
            .child(components::meta(format!(
                "{} discovered source{} · NDI Browser elements use ndi://<source name>",
                ndi.sources.len(),
                if ndi.sources.len() == 1 { "" } else { "s" }
            )))
            .child(components::btn(
                "ndi-refresh",
                "Refresh devices & sources",
                BtnKind::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.refresh_media_devices();
                    cx.notify();
                }),
            )),
    );
    if ndi.sources.is_empty() {
        body = body.child(components::meta(
            "No NDI sources discovered yet. Ensure NDI Tools/SDK runtime is installed and sources are on the network.",
        ));
    }
    for source in &ndi.sources {
        let name = source.name.clone();
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(rgb(t::card_raised()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(t::TEXT_SM))
                                .text_color(rgb(t::fg()))
                                .child(source.name.clone()),
                        )
                        .child(components::meta(if source.url.is_empty() {
                            "NDI source".to_string()
                        } else {
                            source.url.clone()
                        })),
                )
                .child(components::btn(
                    "ndi-add-layer",
                    "Add as layer",
                    BtnKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.add_ndi_source_layer(&name);
                        cx.notify();
                    }),
                )),
        );
    }
    components::panel("NDI sources", None, body.into_any_element())
}

fn capability_row(label: &str, available: bool, detail: &str) -> AnyElement {
    components::kv(
        label,
        if available {
            format!("Available · {detail}")
        } else {
            format!("Unavailable · {detail}")
        },
    )
}

fn capabilities_panel(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let capabilities = app.core.media_device_catalog().capabilities.clone();
    let catalog = app.core.media_device_catalog().clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w_full()
        .child(capability_row(
            "X11 display capture",
            capabilities.screen_capture,
            "ffmpeg x11grab + xwininfo (Linux/XWayland)",
        ))
        .child(capability_row(
            "X11 window capture",
            capabilities.window_capture,
            "xwininfo window geometry + x11grab",
        ))
        .child(capability_row(
            "Browser source",
            capabilities.browser_source,
            "headless Chrome/Chromium via CDP; screenshot-only, no browser audio",
        ))
        .child(capability_row(
            "NDI receive",
            capabilities.ndi_receive,
            catalog
                .ndi_runtime
                .as_deref()
                .unwrap_or("optional NDI 6 runtime not installed"),
        ))
        .child(capability_row(
            "NDI send / output",
            capabilities.ndi_send,
            "receive-only in the native stack",
        ))
        .child(capability_row(
            "Native Wayland capture",
            capabilities.wayland_capture,
            "XWayland works through X11 capture",
        ))
        .child(capability_row(
            "In-app TLS termination",
            capabilities.native_tls,
            "internet delivery uses an external TLS reverse proxy",
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .child(components::meta(
                    "Capabilities reflect this host and installed optional runtimes; unavailable paths report explicit errors and never fabricate sources.",
                ))
                .child(components::btn(
                    "capabilities-refresh",
                    "Refresh probe",
                    BtnKind::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.refresh_media_devices();
                        cx.notify();
                    }),
                )),
        );
    components::panel(
        "External media capabilities",
        None,
        body.into_any_element(),
    )
}
