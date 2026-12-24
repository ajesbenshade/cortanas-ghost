//! Home — the landing surface. A device-glance strip plus the now-playing card
//! (reused from the Spotify page; the standalone Spotify tab folds into Home).

use crate::dom;
use encore_common::protocol::{BtAction, ClientMsg, LedAnimation};
use std::cell::Cell;
use wasm_bindgen::JsCast;

const ICON_PREV: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 5.5a1 1 0 0 0-2 0v13a1 1 0 0 0 2 0V13l9.4 5.6a1 1 0 0 0 1.6-.86V6.26a1 1 0 0 0-1.6-.86L7 11V5.5z"/></svg>"#;
const ICON_NEXT: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M17 5.5a1 1 0 0 1 2 0v13a1 1 0 0 1-2 0V13l-9.4 5.6A1 1 0 0 1 6 17.74V6.26a1 1 0 0 1 1.6-.86L17 11V5.5z"/></svg>"#;
const ICON_PLAY: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5.14v13.72a1 1 0 0 0 1.54.84l10.3-6.86a1 1 0 0 0 0-1.68L9.54 4.3A1 1 0 0 0 8 5.14z"/></svg>"#;
const ICON_PAUSE: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="4.5" width="4" height="15" rx="1"/><rect x="14" y="4.5" width="4" height="15" rx="1"/></svg>"#;

thread_local! {
    static LAST_UNMUTED: Cell<u8> = const { Cell::new(70) };
}

pub fn render(container: &web_sys::Element) {
    // Pull current BT status so the Stage BT card resolves immediately.
    crate::ws::send_msg(&ClientMsg::BluetoothControl(BtAction::RequestStatus));

    // Single centered theatre column (CSS .stage caps width on desktop).
    let stage = dom::el("div", "stage", None);
    stage.set_id("stage");

    // ── Source Tuner: backlit dial, active source derived from playback. ──
    // Indicator + navigation, not a switch (no source-switch protocol message).
    let tuner_wrap = crate::components::section_header::section_header("Source");
    let tuner_host = dom::el("div", "stage-tuner", None);
    tuner_host.set_id("stage-tuner");
    crate::graphics::tuner::render(&tuner_host);
    dom::append(&stage, &tuner_wrap);
    dom::append(&stage, &tuner_host);

    // ── Ovation now-playing (rings + transport + player volume + settings). ──
    // spotify::render builds the rings and keeps every sp-* id update() drives.
    let spotify_enabled =
        crate::state::with(|s| s.config.as_ref().map(|c| c.spotify_enabled).unwrap_or(true));
    // Wrap the Spotify card so it can yield to the BT now-playing card when
    // Bluetooth is the active source.
    let sp_wrap = dom::el("div", "", None);
    sp_wrap.set_id("stage-spotify-wrap");
    if spotify_enabled {
        crate::pages::spotify::render(&sp_wrap);
    } else {
        let es = crate::components::async_state::empty(
            "Spotify is off. Turn it on in Settings \u{203a} System \u{203a} Advanced.",
        );
        dom::append(&sp_wrap, &es);
    }
    dom::append(&stage, &sp_wrap);

    // ── Bluetooth now-playing — shown when BT is the active source. ──
    render_bt_nowplaying(&stage);

    // ── Music now-playing (Apple Music / AirPlay) — shown when Music is active. ──
    render_music_nowplaying(&stage);

    // ── Slim status / quick strip. ──
    render_status_quick(&stage);

    dom::append(container, &stage);
    update();
}

pub fn update() {
    let spotify_enabled =
        crate::state::with(|s| s.config.as_ref().map(|c| c.spotify_enabled).unwrap_or(true));
    // When Bluetooth or Music is the active source, surface its now-playing card
    // and let the Spotify card step aside.
    let source = crate::state::with(crate::state::active_source);
    let bt_active = source == "bluetooth";
    let music_active = source == "music";
    if let Some(w) = dom::get_el("stage-spotify-wrap") {
        dom::set_style(
            &w,
            "display",
            if bt_active || music_active {
                "none"
            } else {
                ""
            },
        );
    }
    if spotify_enabled && !bt_active && !music_active {
        crate::pages::spotify::update();
    }
    update_bt_nowplaying(bt_active);
    update_music_nowplaying(music_active);
    crate::graphics::tuner::update();
    refresh_glance();

    refresh_master_row();
}

fn set_icon_if_changed(id: &str, svg: &str) {
    if let Some(el) = dom::get_el(id) {
        if el.inner_html() != svg {
            el.set_inner_html(svg);
        }
    }
}

fn transport_button(id: &str, class: &str, svg: &str, label: &str) -> web_sys::Element {
    let btn = dom::el("button", class, None);
    btn.set_id(id);
    btn.set_inner_html(svg);
    dom::set_attr(&btn, "aria-label", label);
    btn
}

/// Build the Stage Bluetooth now-playing card (hidden until BT is active).
fn render_bt_nowplaying(container: &web_sys::Element) {
    let card = dom::el("div", "card", None);
    card.set_id("stage-bt-np");
    dom::set_style(&card, "display", "none");
    dom::append(&card, &dom::el("div", "card-title", Some("Bluetooth")));
    let title = dom::el("div", "", None);
    title.set_id("stage-bt-title");
    dom::set_style(&title, "font-size", "1.15rem");
    dom::set_style(&title, "font-weight", "600");
    dom::append(&card, &title);
    let artist = dom::el("div", "text-muted", None);
    artist.set_id("stage-bt-artist");
    dom::append(&card, &artist);

    crate::components::nowplaying::render(&card, "stage-bt");

    let controls = dom::el("div", "sp-transport", None);
    let prev = transport_button("stage-bt-prev", "sp-btn-skip", ICON_PREV, "Previous track");
    dom::on_click(&prev, || send_bt_transport("prev"));
    dom::append(&controls, &prev);
    let pp = transport_button(
        "stage-bt-playpause",
        "sp-btn-play",
        ICON_PLAY,
        "Play or pause",
    );
    dom::on_click(&pp, || {
        let playing = crate::state::with(|s| s.bt_status.as_ref().is_some_and(|st| st.playing));
        send_bt_transport(if playing { "pause" } else { "play" });
    });
    dom::append(&controls, &pp);
    let next = transport_button("stage-bt-next", "sp-btn-skip", ICON_NEXT, "Next track");
    dom::on_click(&next, || send_bt_transport("next"));
    dom::append(&controls, &next);
    dom::append(&card, &controls);
    dom::append(container, &card);
}

fn send_bt_transport(key: &str) {
    crate::ws::send_msg(&ClientMsg::BluetoothControl(BtAction::Transport {
        key: key.into(),
    }));
}

/// Show and populate the Stage BT now-playing card when BT is the active source.
fn update_bt_nowplaying(bt_active: bool) {
    let Some(card) = dom::get_el("stage-bt-np") else {
        return;
    };
    if !bt_active {
        dom::set_style(&card, "display", "none");
        return;
    }
    dom::set_style(&card, "display", "");
    crate::state::with(|s| {
        let (title, artist) = match s.bt_track.as_ref() {
            Some(t) if !t.title.is_empty() => (t.title.clone(), t.artist.clone()),
            _ => {
                // Connected but no metadata yet — name the device instead.
                let name = s
                    .bt_status
                    .as_ref()
                    .and_then(|st| st.connected.as_ref())
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "Bluetooth audio".to_string());
                (name, String::new())
            }
        };
        if let Some(el) = dom::get_el("stage-bt-title") {
            dom::set_text(&el, &title);
        }
        if let Some(el) = dom::get_el("stage-bt-artist") {
            dom::set_text(&el, &artist);
            dom::set_style(&el, "display", if artist.is_empty() { "none" } else { "" });
        }
        let playing = s.bt_status.as_ref().is_some_and(|st| st.playing);
        set_icon_if_changed(
            "stage-bt-playpause",
            if playing { ICON_PAUSE } else { ICON_PLAY },
        );
        crate::components::nowplaying::update("stage-bt", s.bt_playstatus.as_ref());
    });
}

/// Build the Stage Music now-playing card (hidden until Music is active).
fn render_music_nowplaying(container: &web_sys::Element) {
    let card = dom::el("div", "card music-np", None);
    card.set_id("stage-music-np");
    dom::set_style(&card, "display", "none");
    let service = dom::el("div", "card-title", Some("Music"));
    service.set_id("stage-music-service");
    dom::append(&card, &service);

    let row = dom::el("div", "music-np-row", None);
    let cover = dom::create_el("img");
    cover.set_id("stage-music-cover");
    dom::set_class(&cover, "music-np-cover");
    dom::set_attr(&cover, "alt", "");
    dom::append(&row, &cover);
    let text = dom::el("div", "music-np-text", None);
    let title = dom::el("div", "music-np-title", None);
    title.set_id("stage-music-title");
    dom::append(&text, &title);
    let artist = dom::el("div", "text-muted", None);
    artist.set_id("stage-music-artist");
    dom::append(&text, &artist);
    let album = dom::el("div", "text-muted text-sm", None);
    album.set_id("stage-music-album");
    dom::append(&text, &album);
    dom::append(&row, &text);
    dom::append(&card, &row);

    let controls = dom::el("div", "sp-transport music-np-controls", None);
    let prev = transport_button(
        "stage-music-prev",
        "sp-btn-skip",
        ICON_PREV,
        "Previous track",
    );
    dom::on_click(&prev, || {
        crate::ws::send_msg(&ClientMsg::MusicControl {
            action: "previous".into(),
        });
    });
    dom::append(&controls, &prev);
    let pp = transport_button(
        "stage-music-playpause",
        "sp-btn-play",
        ICON_PLAY,
        "Play or pause",
    );
    dom::on_click(&pp, || {
        let playing = crate::state::with(|s| s.music.as_ref().is_some_and(|m| m.playing));
        crate::ws::send_msg(&ClientMsg::MusicControl {
            action: if playing { "pause" } else { "play" }.into(),
        });
    });
    dom::append(&controls, &pp);
    let next = transport_button("stage-music-next", "sp-btn-skip", ICON_NEXT, "Next track");
    dom::on_click(&next, || {
        crate::ws::send_msg(&ClientMsg::MusicControl {
            action: "next".into(),
        });
    });
    dom::append(&controls, &next);
    dom::append(&card, &controls);
    let hint = dom::el(
        "div",
        "text-sm text-muted mt-8",
        Some(
            "Say \u{201C}Hey Cortana, play\u{2026}\u{201D} or AirPlay to \u{201C}Cortana\u{201D}.",
        ),
    );
    hint.set_id("stage-music-hint");
    dom::append(&card, &hint);
    dom::append(container, &card);
}

/// Show and populate the Stage Music card when Music is the active source.
fn update_music_nowplaying(active: bool) {
    let Some(card) = dom::get_el("stage-music-np") else {
        return;
    };
    if !active {
        dom::set_style(&card, "display", "none");
        return;
    }
    dom::set_style(&card, "display", "");
    let m = crate::state::with(|s| s.music.clone()).unwrap_or_default();
    let set = |id: &str, text: &str| {
        if let Some(el) = dom::get_el(id) {
            dom::set_text(&el, text);
            dom::set_style(&el, "display", if text.is_empty() { "none" } else { "" });
        }
    };
    set(
        "stage-music-service",
        if m.service.is_empty() {
            "Music"
        } else {
            &m.service
        },
    );
    // Some AirPlay senders (videos, browsers, a Mac's system sound) send no track info.
    let fallback = if m.service.is_empty() {
        "Music over Wi-Fi".to_string()
    } else {
        format!("Playing from {}", m.service)
    };
    set(
        "stage-music-title",
        if m.title.is_empty() {
            &fallback
        } else {
            &m.title
        },
    );
    set("stage-music-artist", &m.artist);
    set("stage-music-album", &m.album);
    set(
        "stage-music-hint",
        if m.title.is_empty() {
            "Say \u{201C}Hey Cortana, play\u{2026}\u{201D} or AirPlay to \u{201C}Cortana\u{201D}."
        } else {
            ""
        },
    );
    if let Some(img) = dom::get_el("stage-music-cover") {
        if m.cover_url.is_empty() {
            dom::set_style(&img, "display", "none");
        } else {
            if img.get_attribute("src").as_deref() != Some(m.cover_url.as_str()) {
                dom::set_attr(&img, "src", &m.cover_url);
            }
            dom::set_style(&img, "display", "");
        }
    }
    set_icon_if_changed(
        "stage-music-playpause",
        if m.playing { ICON_PAUSE } else { ICON_PLAY },
    );
}

fn render_status_quick(container: &web_sys::Element) {
    let card = dom::el("div", "card stage-strip", None);

    // Glance chips (online/grouped/CPU+temp) live here; refresh_glance fills them.
    let glance = dom::el("div", "home-glance", None);
    let chips = dom::el("div", "home-glance-chips", None);
    chips.set_id("home-glance-chips");
    dom::append(&glance, &chips);
    let status_link = dom::el("button", "home-glance-link", Some("Status \u{203a}"));
    dom::on_click(&status_link, || {
        dom::window()
            .location()
            .set_hash("settings/system/status")
            .ok();
    });
    dom::append(&glance, &status_link);
    dom::append(&card, &glance);

    // Inline master row: Mute / − / slider / +. Replaces the wrap-to-mute chip
    // so a tap can turn volume down without cycling through 100%.
    let vol = crate::state::with(|s| s.master_volume);
    if vol > 0 {
        LAST_UNMUTED.with(|c| c.set(vol));
    }
    let row = dom::el("div", "stage-master-row", None);
    row.set_id("stage-master-chip");
    let mute = dom::el(
        "button",
        "btn btn-sm",
        Some(if vol == 0 { "Unmute" } else { "Mute" }),
    );
    mute.set_id("stage-master-mute");
    dom::set_attr(&mute, "aria-label", "Mute or unmute");
    dom::on_click(&mute, || {
        let next = crate::state::with(|s| {
            if s.master_volume == 0 {
                LAST_UNMUTED.with(|c| c.get().max(10))
            } else {
                LAST_UNMUTED.with(|c| c.set(s.master_volume));
                0
            }
        });
        apply_master_volume(next);
    });
    let minus = dom::el("button", "btn btn-sm", Some("−"));
    minus.set_id("stage-master-minus");
    dom::set_attr(&minus, "aria-label", "Turn volume down");
    dom::on_click(&minus, || {
        let next = crate::state::with(|s| s.master_volume.saturating_sub(5));
        apply_master_volume(next);
    });
    let slider = dom::create_el("input");
    slider.set_id("stage-master-slider");
    dom::set_attr(&slider, "type", "range");
    dom::set_attr(&slider, "min", "0");
    dom::set_attr(&slider, "max", "100");
    dom::set_attr(&slider, "value", &vol.to_string());
    dom::set_attr(&slider, "aria-label", "Master volume");
    dom::on_input(&slider, |value| {
        if let Ok(v) = value.parse::<u8>() {
            apply_master_volume(v.min(100));
        }
    });
    let plus = dom::el("button", "btn btn-sm", Some("+"));
    plus.set_id("stage-master-plus");
    dom::set_attr(&plus, "aria-label", "Turn volume up");
    dom::on_click(&plus, || {
        let next = crate::state::with(|s| s.master_volume.saturating_add(5).min(100));
        apply_master_volume(next);
    });
    let label = dom::el("span", "stage-master-label", Some(&master_chip_label(vol)));
    label.set_id("stage-master-label");
    dom::append(&row, &mute);
    dom::append(&row, &minus);
    dom::append(&row, &slider);
    dom::append(&row, &plus);
    dom::append(&row, &label);
    dom::append(&card, &row);

    // Light scenes — one-tap LED ring presets (preserved exactly).
    let scenes_label = dom::el("div", "stat-label mb-8", Some("Lights"));
    dom::append(&card, &scenes_label);
    let row = dom::el("div", "flex gap-8", None);
    for (name, anim) in [
        (
            "Warm",
            LedAnimation::Solid {
                r: 255,
                g: 150,
                b: 60,
            },
        ),
        (
            "Cool",
            LedAnimation::Solid {
                r: 120,
                g: 180,
                b: 255,
            },
        ),
        (
            "Bright",
            LedAnimation::Solid {
                r: 255,
                g: 255,
                b: 255,
            },
        ),
        ("Off", LedAnimation::Off),
    ] {
        let btn = dom::el("button", "btn btn-sm", Some(name));
        dom::set_style(&btn, "flex", "1");
        dom::on_click(&btn, move || {
            crate::ws::send_msg(&ClientMsg::SetLed(anim.clone()));
            crate::components::toast::success(&format!("Lights: {}", name));
        });
        dom::append(&row, &btn);
    }
    dom::append(&card, &row);

    dom::append(container, &card);
}

fn refresh_glance() {
    let Some(chips) = dom::get_el("home-glance-chips") else {
        return;
    };
    dom::clear(&chips);
    let (connected, cpu, temp, grouped) = crate::state::with(|s| {
        let cpu = s
            .cpu_history
            .back()
            .copied()
            .or_else(|| s.system.as_ref().map(|sys| sys.cpu_percent));
        let temp = s
            .system
            .as_ref()
            .and_then(|sys| sys.temperature_mc)
            .map(|mc| format!("{:.0}\u{00B0}C", mc as f64 / 1000.0));
        (s.connected, cpu, temp, s.group_status.is_some())
    });
    add_chip(&chips, if connected { "Online" } else { "Offline" });
    add_chip(&chips, if grouped { "Grouped" } else { "Solo" });
    // One chip for both CPU figures — a bare "77°C" on its own read as an
    // unlabeled mystery; pairing it with load names it as a CPU temperature.
    match (cpu, temp) {
        (Some(c), Some(t)) => add_chip(&chips, &format!("CPU {}% \u{00B7} {}", c, t)),
        (Some(c), None) => add_chip(&chips, &format!("CPU {}%", c)),
        (None, Some(t)) => add_chip(&chips, &format!("CPU {}", t)),
        (None, None) => {}
    }
}

fn add_chip(parent: &web_sys::Element, text: &str) {
    let chip = dom::el("span", "home-chip", Some(text));
    dom::append(parent, &chip);
}

fn apply_master_volume(next: u8) {
    if next > 0 {
        LAST_UNMUTED.with(|c| c.set(next));
    }
    crate::state::with_mut(|s| s.master_volume = next);
    crate::ws::send_msg(&ClientMsg::SetMasterVolume(next));
    refresh_master_row();
}

fn refresh_master_row() {
    let v = crate::state::with(|s| s.master_volume);
    if let Some(el) = dom::get_el("stage-master-slider") {
        if let Some(input) = el.dyn_ref::<web_sys::HtmlInputElement>() {
            if input.value() != v.to_string() {
                input.set_value(&v.to_string());
            }
        }
    }
    if let Some(el) = dom::get_el("stage-master-label") {
        dom::set_text(&el, &master_chip_label(v));
    }
    if let Some(el) = dom::get_el("stage-master-mute") {
        dom::set_text(&el, if v == 0 { "Unmute" } else { "Mute" });
    }
}

/// Caption for the Stage master-volume row. Pure so it is unit-tested.
fn master_chip_label(vol: u8) -> String {
    if vol == 0 {
        "Master muted".to_string()
    } else {
        format!("Master {}%", vol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_chip_label_formats() {
        assert_eq!(master_chip_label(0), "Master muted");
        assert_eq!(master_chip_label(1), "Master 1%");
        assert_eq!(master_chip_label(30), "Master 30%");
        assert_eq!(master_chip_label(100), "Master 100%");
    }
}
