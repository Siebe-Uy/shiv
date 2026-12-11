//! Browse Mod Detail screen, 24-image gallery, metadata card, download picker, and registries modals.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{
    Color, Cursor, El, ScrollPos, ScrollSpec, SurfaceFit, col, el, icon, row, spacer, text,
};
use rune_kit::{
    Button, ButtonVariant, Checkbox, ControlSize, Kit, ScrollBar, SegmentedControl, Switch,
};
use shiv_api::ModDto;
use shiv_app::format::{fmt_count, fmt_size};
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_app::thumbs::thumb_url;
use shiv_core::link::is_web_link;

use super::list_view::install_control;
use super::worker::download_and_install_files;
use super::{BrowseState, DETAIL_METRIC, DETAIL_TITLE, Hooks, PickerInstallMode};
use crate::detail_tabs;
use crate::i18n;
use crate::icons;
use crate::settings::{self, SettingsUiState, SourcesHooks};
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

pub(super) fn detail_view<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let back_btn = el().key("back").child(
        Button::new(i18n::back_to_browse())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Large)
            .icon(&icons::ARROW_LEFT)
            .on_press(move |s: &mut S| write(s).close_detail())
            .build(kit),
    );

    if state.detail.as_ref().is_some_and(|d| d.local_only) {
        let name = state
            .detail
            .as_ref()
            .map_or_else(String::new, |d| d.name.clone());
        return col()
            .key("detail-root")
            .w_full()
            .h_full()
            .padding(22.0)
            .gap(16.0)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(back_btn)
                    .child(text(name).font(DETAIL_TITLE).color(p.text)),
            )
            .child(detail_tabs::tabs_panel(
                &state.detail_tabs,
                p,
                kit,
                hooks.read_tabs,
                hooks.write_tabs,
                hooks.handle_of,
            ));
    }

    let Some(id) = state.selected_id.as_deref() else {
        return el();
    };
    let Some(m) = state.find_mod(id) else {
        return col()
            .key("detail-root")
            .w_full()
            .h_full()
            .padding(22.0)
            .gap(14.0)
            .child(back_btn)
            .child(
                text(i18n::mod_not_found())
                    .font(type_::BODY)
                    .color(p.text_muted),
            );
    };

    let gallery_box = detail_gallery(state, m, p, kit, hooks);
    let side_col = detail_meta_card(state, m, game_running, p, kit, hooks);
    let top_bar = detail_top_bar::<S>(state, m, back_btn, p, kit, hooks);

    col()
        .key("detail-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(top_bar)
        .child(row().w_full().gap(16.0).child(gallery_box).child(side_col))
        .child(detail_tabs::tabs_panel(
            &state.detail_tabs,
            p,
            kit,
            hooks.read_tabs,
            hooks.write_tabs,
            hooks.handle_of,
        ))
}

fn detail_top_bar<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    back_btn: El,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let toggle_nsfw = hooks.toggle_nsfw;
    let nsfw_on = state.show_nsfw;

    let mut top_bar = row().w_full().gap(10.0).center_y().child(back_btn).child(
        text(m.name.clone())
            .font(DETAIL_TITLE)
            .color(p.text)
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );

    if m.is_nsfw {
        top_bar = top_bar
            .child(ui_kit::pill(
                i18n::nsfw_label(),
                p.danger_soft,
                p.danger.alpha(0.45),
                p.danger,
            ))
            .child(
                el().key("detail-nsfw-sw").child(
                    Switch::new(nsfw_on)
                        .label(i18n::show_nsfw_label())
                        .on_toggle(move |s: &mut S| toggle_nsfw(s, !nsfw_on))
                        .build(kit),
                ),
            );
    }

    if let Some((platform, don_url)) = m.donation_link() {
        let u = don_url.to_owned();
        top_bar = top_bar.child(
            el().key("detail-donate").child(
                Button::new(i18n::browse_detail_support_on(platform))
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-donate",
                            u.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }

    if let Some(web_url) = m
        .remote_url
        .as_deref()
        .filter(|u| is_web_link(u))
        .map(ToOwned::to_owned)
    {
        top_bar = top_bar.child(
            el().key("detail-web-link").child(
                Button::new(i18n::detail_open_source())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Large)
                    .icon(&icons::EXTERNAL)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-link",
                            web_url.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }

    top_bar
}

fn detail_gallery<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let obscure = m.is_nsfw && !state.show_nsfw;
    let (urls, active_idx) = state
        .detail
        .as_ref()
        .map_or((&[][..], 0), |d| (d.gallery.as_slice(), d.gallery_idx));

    let active_url = urls
        .get(active_idx)
        .map(|s| std::borrow::Cow::Borrowed(s.as_str()))
        .or_else(|| {
            state
                .find_thumb_url(&m.id)
                .map(std::borrow::Cow::Borrowed)
                .or_else(|| thumb_url(m).map(std::borrow::Cow::Owned))
        });
    let mut main_img = el()
        .size(416.0, 234.0)
        .clip_rounded(radius::MD)
        .fill(p.sunken)
        .border(1.0, p.border_strong);

    if let Some(url) = active_url.as_deref() {
        if let Some(px) = state.gallery_pixels.get_display(url, obscure) {
            main_img = main_img.pixels_fit(px, SurfaceFit::Fit);
        } else {
            state.gallery_thumbs.request_with_blur(url, obscure);
            if let Some(px) = state.thumb_pixels.get_display(url, obscure) {
                main_img = main_img.pixels_fit(px, SurfaceFit::Fit);
            }
        }
    }
    if urls.len() > 1 {
        let prev = urls[(active_idx + urls.len() - 1) % urls.len()].as_str();
        let next = urls[(active_idx + 1) % urls.len()].as_str();
        if state.gallery_pixels.get_display(prev, obscure).is_none() {
            state.gallery_thumbs.request_with_blur(prev, obscure);
        }
        if state.gallery_pixels.get_display(next, obscure).is_none() {
            state.gallery_thumbs.request_with_blur(next, obscure);
        }
    }

    let mut box_col = col().w(416.0).gap(8.0).child(main_img);
    if urls.len() > 1 {
        let nav = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                Button::new(i18n::previous_label())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).step_gallery(-1))
                    .build(kit),
            )
            .child(spacer())
            .child(
                text(format!("{} / {}", active_idx + 1, urls.len()))
                    .font(MICRO_MONO)
                    .color(p.text_muted),
            )
            .child(spacer())
            .child(
                Button::new(i18n::next_label())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).step_gallery(1))
                    .build(kit),
            );
        let mut strip = row().w_full().gap(6.0);
        for (i, u) in urls.iter().take(6).enumerate() {
            let sel = i == active_idx;
            let mut tile = el()
                .key(format!("gthumb-{i}"))
                .size(64.0, 36.0)
                .clip_rounded(4.0)
                .cursor(Cursor::Pointer)
                .fill(p.sunken)
                .border(
                    if sel { 2.0 } else { 1.0 },
                    if sel { p.accent } else { p.border },
                );
            if let Some(px) = state
                .gallery_pixels
                .get_display(u, obscure)
                .or_else(|| state.thumb_pixels.get_display(u, obscure))
            {
                tile = tile.pixels_fit(px, SurfaceFit::Fill);
            }
            strip = strip.child(tile.on_press(move |s: &mut S| {
                if let Some(d) = &mut write(s).detail {
                    d.gallery_idx = i;
                }
            }));
        }
        box_col = box_col.child(nav).child(strip);
    }
    box_col
}

fn detail_meta_card<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let author = m
        .author
        .as_deref()
        .unwrap_or_else(|| i18n::unknown_author());
    let category = m.category.as_deref().unwrap_or_else(|| i18n::none_label());
    let hero = m.hero.as_deref().unwrap_or_else(|| i18n::all_heroes());

    let mut pills = row().w_full().gap(6.0).center_y();
    if let Some(cat) = m.category.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(cat, p.pill, p.border, p.text_muted));
    }
    if let Some(h) = m.hero.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(
            h,
            p.accent_soft,
            p.accent.alpha(0.4),
            p.accent,
        ));
    }
    pills = pills
        .child(spacer())
        .child(install_control(state, m, game_running, p, kit, hooks));

    let author_el = if let Some(a) = m.author.clone() {
        el().cursor(Cursor::Pointer)
            .child(text(a.clone()).font(type_::BODY).color(p.accent))
            .on_press(move |s: &mut S| {
                let b = write(s);
                b.close_detail();
                b.author_filter = Some(a.clone());
                b.apply_filter();
            })
    } else {
        text(author.to_owned()).font(type_::BODY).color(p.text)
    };

    let mut card = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .padding(16.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(pills)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::detail_author())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .w(96.0),
                )
                .child(author_el),
        )
        .child(meta_pair(i18n::detail_category(), category, p))
        .child(meta_pair(i18n::detail_hero(), hero, p));

    if let Some(date) = m
        .remote_added_at
        .as_deref()
        .map(|s| s.get(..10).unwrap_or(s))
    {
        card = card.child(meta_pair(i18n::detail_added(), date, p));
    }
    if let Some(ver) = m.version() {
        card = card.child(meta_pair(i18n::browse_detail_version(), ver, p));
    }

    card.child(
        row()
            .w_full()
            .gap(10.0)
            .pt(4.0)
            .child(detail_metric_tile(
                &icons::DOWNLOAD,
                fmt_count(m.download_count),
                i18n::downloads_label(),
                p.accent,
                p,
            ))
            .child(detail_metric_tile(
                &icons::HEART,
                fmt_count(m.likes),
                i18n::likes_label(),
                p.ok,
                p,
            )),
    )
}

fn detail_metric_tile(
    glyph: &'static rune::Icon,
    value: String,
    label: &str,
    tone: Color,
    p: &Palette,
) -> El {
    row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(10.0)
        .center_y()
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(icon(glyph, 16.0).color(tone))
        .child(
            col()
                .gap(2.0)
                .child(text(value).font(DETAIL_METRIC).color(p.text))
                .child(text(label.to_owned()).font(MICRO_MONO).color(p.text_subtle)),
        )
}

fn meta_pair(label: &str, value: &str, p: &Palette) -> El {
    row()
        .w_full()
        .center_y()
        .child(
            text(label.to_owned())
                .font(MICRO_MONO)
                .color(p.text_subtle)
                .w(96.0),
        )
        .child(text(value.to_owned()).font(type_::BODY).color(p.text))
}

fn picker_file_row<S: 'static>(
    picker: &super::DownloadPickerModal,
    idx: usize,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let entry = &picker.entries[idx];
    let checked = picker.selected.contains(&idx);
    let already_here = picker.is_entry_installed(idx);
    let name = entry.file.name.clone();
    let mut file_row = row()
        .key(format!("dl-file-{idx}"))
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if checked { p.accent_soft } else { p.sunken })
        .border(1.0, if checked { p.accent } else { p.border })
        .hover_fill(if checked {
            p.accent_soft
        } else {
            p.surface_raised
        })
        .on_press(move |s: &mut S| {
            if let Some(m) = write(s).download_picker_mut() {
                m.toggle(idx);
            }
        })
        .child(
            el().key(format!("dl-check-{idx}")).child(
                Checkbox::new(checked)
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = write(s).download_picker_mut() {
                            m.toggle(idx);
                        }
                    })
                    .build(kit),
            ),
        )
        .child(
            text(name.clone())
                .font(type_::LABEL)
                .color(p.text)
                .help(name)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        );
    if already_here {
        file_row = file_row.child(ui_kit::pill(
            i18n::installed_label(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        ));
    }
    file_row.child(
        text(fmt_size(entry.file.size))
            .font(MICRO_MONO)
            .color(p.text_muted),
    )
}

fn picker_summary_bar<S: 'static>(
    picker: &super::DownloadPickerModal,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let selected_count = picker.selected.len();
    let all_selected = !picker.entries.is_empty() && selected_count == picker.entries.len();
    let total_bytes = picker.selected_total_bytes();
    let summary_text = if selected_count == 0 {
        i18n::browse_picker_available(picker.entries.len())
    } else if total_bytes > 0 {
        format!(
            "{}  \u{b7}  {}",
            i18n::browse_picker_selected(selected_count),
            fmt_size(Some(total_bytes))
        )
    } else {
        i18n::browse_picker_selected(selected_count)
    };
    let toggle_all_label = if all_selected {
        i18n::clear()
    } else {
        i18n::browse_picker_select_all()
    };
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(summary_text)
                .font(MICRO_MONO)
                .color(p.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            el().key("download-picker-toggle-all").child(
                Button::new(toggle_all_label)
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| {
                        if let Some(m) = write(s).download_picker_mut() {
                            if all_selected {
                                m.clear_selection();
                            } else {
                                m.select_all();
                            }
                        }
                    })
                    .build(kit),
            ),
        )
}

fn picker_mode_bar<S: 'static>(
    mode: PickerInstallMode,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mode_labels = [
        i18n::browse_picker_mode_add(),
        i18n::browse_picker_mode_replace(),
    ];
    let mode_idx = usize::from(mode == PickerInstallMode::Replace);
    el().key("download-picker-mode").child(
        SegmentedControl::new(&mode_labels, Some(mode_idx))
            .fit()
            .on_pick(move |s: &mut S, i, _| {
                if let Some(m) = write(s).download_picker_mut() {
                    m.mode = if i == 1 {
                        PickerInstallMode::Replace
                    } else {
                        PickerInstallMode::Add
                    };
                }
            })
            .build(kit),
    )
}

/// Renders the multi-file `DownloadPicker` modal over the window if open.
pub(crate) fn download_picker_modal<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let picker = state.download_picker()?;
    let write = hooks.write;
    let mod_dto = state.find_mod(&picker.mod_id).cloned()?;

    let mut list = col().w_full().gap(8.0);
    for idx in 0..picker.entries.len() {
        list = list.child(picker_file_row(picker, idx, p, kit, write));
    }

    let scroll_y = Arc::clone(&picker.scroll_y_bits);
    let max_scroll = Arc::clone(&picker.max_scroll_bits);
    let list_viewport = col()
        .key("download-picker-scroll")
        .w_full()
        .shrink()
        .min_h(0.0)
        .max_h(360.0)
        .focusable(true)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |pos: ScrollPos| {
            scroll_y.store(pos.offset[1].to_bits(), Ordering::Relaxed);
            max_scroll.store(pos.max[1].to_bits(), Ordering::Relaxed);
        })
        .child(list.pr(14.0))
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit));

    let selected_count = picker.selected.len();
    let install_label = if selected_count == 0 {
        i18n::install_label().to_owned()
    } else if picker.mode == PickerInstallMode::Add {
        i18n::browse_picker_add_count(selected_count)
    } else {
        i18n::browse_picker_install_count(selected_count)
    };
    let selected_entries = picker.selected_entries();
    let mode = picker.mode;
    let allowed_origins = picker.allowed_origins.clone();
    let mut install_btn = Button::new(install_label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            download_and_install_files(
                s,
                mod_dto.clone(),
                selected_entries.clone(),
                mode,
                allowed_origins.clone(),
                hooks,
            );
        });
    if selected_count == 0 {
        install_btn = install_btn.state(rune_kit::State::Disabled);
    }

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::browse_detail_choose_file())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(picker.mod_name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text)
                .w_full()
                .truncate(),
        );
    if picker.already_installed {
        card = card.child(picker_mode_bar(picker.mode, kit, write));
    }
    let card = card
        .child(picker_summary_bar(picker, p, kit, write))
        .child(list_viewport)
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).close_modal())
                .build(kit),
            el().key("download-picker-install")
                .child(install_btn.build(kit)),
        ]));

    Some(ui_kit::modal_backdrop(
        "download-picker-dlg",
        ui_kit::DialogSize::Large,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).close_modal())),
    ))
}

/// Renders the Browse "Manage registries" modal dialog over the window when open.
pub(crate) fn registries_modal<S: 'static>(
    state: &BrowseState,
    ui: &SettingsUiState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
    sources_hooks: SourcesHooks<S>,
) -> Option<El> {
    if !state.is_registries_open() {
        return None;
    }

    let body = settings::registries_manager_body(
        ui,
        state.gamebanana_enabled,
        state.bundle.catalog_len,
        p,
        kit,
        sources_hooks,
    );

    let card = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(i18n::browse_detail_sources_kicker())
                                .font(KICKER)
                                .color(p.text_subtle),
                        )
                        .child(
                            text(i18n::browse_manage_registries())
                                .font(ui_kit::CARD_TITLE)
                                .color(p.text),
                        ),
                )
                .child(
                    el().key("registries-modal-close").child(
                        Button::new(i18n::close_label())
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .icon(&icons::CLOSE)
                            .on_press(move |s: &mut S| write(s).close_modal())
                            .build(kit),
                    ),
                ),
        )
        .child(
            col()
                .key("registries-modal-scroll")
                .w_full()
                .shrink()
                .min_h(0.0)
                .max_h(520.0)
                .scroll(ScrollSpec::default())
                .child(body.pr(12.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );

    Some(ui_kit::modal_backdrop(
        "browse-registries-dlg",
        ui_kit::DialogSize::Large,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).close_modal();
        })),
    ))
}
