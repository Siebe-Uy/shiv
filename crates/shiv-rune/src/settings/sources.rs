//! Custom `dmm-source` registries manager modal body and source toggle/review rows.

use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{El, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, State as KitState, Switch};
use shiv_api::SourceDescriptor;
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::registry::AddedSource;

use super::{
    CARD_TITLE, KICKER, MICRO_MONO, SOURCES_DOCS_URL, SOURCES_GUIDE_URL, SettingsUiState,
    SourcesHooks,
};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, InputSpec};

fn sources_docs_bar<S: 'static>(p: &Palette, kit: &Kit) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::section_sources())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(spacer())
        .child(
            Button::new(i18n::sources_guide())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::EXTERNAL)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-sources-guide",
                        SOURCES_GUIDE_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        )
        .child(
            Button::new(i18n::sources_docs())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::EXTERNAL)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-sources-docs",
                        SOURCES_DOCS_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        )
}

struct SourceRowSpec<S: 'static> {
    row_key: String,
    switch_key: String,
    glyph: &'static rune::Icon,
    title: String,
    subtitle: String,
    count: usize,
    enabled: bool,
    on_toggle: Box<dyn Fn(&mut S) + 'static>,
    action_slot: El,
}

fn source_list_row<S: 'static>(p: &Palette, kit: &Kit, spec: SourceRowSpec<S>) -> El {
    let switch_label = i18n::enable_named(&spec.title);
    let info = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(12.0)
        .center_y()
        .child(
            el().w(30.0)
                .h(30.0)
                .center()
                .radius(6.0)
                .fill(if spec.enabled { p.accent_soft } else { p.pill })
                .border(1.0, if spec.enabled { p.accent } else { p.border })
                .child(icon(spec.glyph, 15.0).color(if spec.enabled {
                    p.accent
                } else {
                    p.text_subtle
                })),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(2.0)
                .child(
                    text(spec.title)
                        .font(CARD_TITLE)
                        .color(if spec.enabled { p.text } else { p.text_muted })
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(spec.subtitle)
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .w_full()
                        .truncate(),
                ),
        );

    let toggle = spec.on_toggle;
    row()
        .key(spec.row_key)
        .w_full()
        .gap(12.0)
        .center_y()
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(info)
        .child(
            el().w(78.0)
                .h(24.0)
                .center()
                .radius(4.0)
                .fill(p.pill)
                .border(1.0, p.border)
                .child(
                    text(i18n::mod_count(spec.count))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(
            el().key(spec.switch_key).child(
                Switch::new(spec.enabled)
                    .label(switch_label)
                    .hide_label()
                    .on_toggle(move |s: &mut S| toggle(s))
                    .build(kit),
            ),
        )
        .child(el().w(78.0).center().child(spec.action_slot))
}

fn add_custom_source_section<S: 'static>(
    ui: &SettingsUiState,
    p: &Palette,
    kit: &Kit,
    hooks: SourcesHooks<S>,
) -> El {
    let add_cb = hooks.add_source;
    let input = InputSpec::new(
        "settings-add-source-input",
        &ui.add_source_input,
        i18n::sources_add_placeholder(),
        hooks.add_source_edit,
    )
    .on_submit(move |s: &mut S, _| add_cb(s))
    .build(p, kit);

    let mut add_btn = Button::new(if ui.add_source_busy {
        i18n::sources_adding()
    } else {
        i18n::sources_add()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| add_cb(s));
    if ui.add_source_busy {
        add_btn = add_btn.state(KitState::Disabled);
    }

    col()
        .w_full()
        .gap(8.0)
        .child(
            text(i18n::settings_sources_add_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(
                    el().key("settings-add-source-btn")
                        .child(add_btn.build(kit)),
                ),
        )
}

/// Renders the custom `dmm-source` registries list and add/review controls.
pub(crate) fn registries_manager_body<S: 'static>(
    ui: &SettingsUiState,
    gamebanana_on: bool,
    catalog_count: usize,
    p: &Palette,
    kit: &Kit,
    hooks: SourcesHooks<S>,
) -> El {
    let gb_cb = hooks.gamebanana_enabled;
    let docs_bar = sources_docs_bar::<S>(p, kit);

    let gb_badge = el()
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.pill)
        .border(1.0, p.border)
        .child(
            text(i18n::settings_sources_built_in())
                .font(MICRO_MONO)
                .color(p.text_subtle),
        );

    let gb_row = source_list_row(
        p,
        kit,
        SourceRowSpec {
            row_key: "src-card-gamebanana".into(),
            switch_key: "settings-gb-switch".into(),
            glyph: &icons::DATABASE,
            title: i18n::sources_gamebanana().to_owned(),
            subtitle: i18n::settings_sources_gb_subtitle().into(),
            count: catalog_count,
            enabled: gamebanana_on,
            on_toggle: Box::new(move |s: &mut S| gb_cb(s, !gamebanana_on)),
            action_slot: gb_badge,
        },
    );

    let mut card = col().w_full().gap(10.0).child(gb_row);

    if ui.saved_sources.is_empty() {
        card = card.child(
            el().px(4.0).py(4.0).child(
                text(i18n::sources_empty())
                    .font(type_::LABEL)
                    .color(p.text_muted),
            ),
        );
    } else {
        for src in &ui.saved_sources {
            let count = ui
                .source_counts
                .get(&(src.origin.clone(), src.source_id.clone()))
                .copied()
                .unwrap_or(0);
            let has_update = ui
                .pending_source_updates
                .iter()
                .any(|u| u.origin == src.origin && u.source_id == src.source_id);
            card = card.child(source_registry_row(p, kit, src, count, has_update, hooks));
        }
    }

    card = card
        .child(el().w_full().h(1.0).fill(p.border).my(4.0))
        .child(add_custom_source_section(ui, p, kit, hooks));

    if let Some(desc) = &ui.pending_source_review {
        card = card.child(source_review_card(p, kit, desc, hooks));
    }

    if let Some(msg) = &ui.add_source_status {
        card = card.child(
            text(msg.clone())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    col().w_full().gap(10.0).child(docs_bar).child(card)
}

fn source_review_card<S: 'static>(
    p: &Palette,
    kit: &Kit,
    desc: &SourceDescriptor,
    hooks: SourcesHooks<S>,
) -> El {
    let confirm = hooks.confirm_add_source;
    let cancel = hooks.cancel_add_source;
    let origins = if desc.download_origins.is_empty() {
        desc.api_origins.join(", ")
    } else {
        desc.download_origins.join(", ")
    };

    col()
        .key("source-review-card")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.surface_raised)
        .border(1.5, p.accent)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::settings_sources_review_kicker())
                        .font(KICKER)
                        .color(p.accent),
                )
                .child(text(desc.name.clone()).font(CARD_TITLE).color(p.text))
                .child(
                    text(format!("({})", desc.source_id))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(
            text(i18n::settings_sources_origins(&origins))
                .font(MICRO_MONO)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(spacer())
                .child(
                    Button::new(i18n::cancel())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| cancel(s))
                        .build(kit),
                )
                .child(
                    Button::new(i18n::sources_add())
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| confirm(s))
                        .build(kit),
                ),
        )
}

fn source_registry_row<S: 'static>(
    p: &Palette,
    kit: &Kit,
    src: &AddedSource,
    count: usize,
    has_update: bool,
    hooks: SourcesHooks<S>,
) -> El {
    let (origin, sid, enabled) = (src.origin.clone(), src.source_id.clone(), src.enabled);
    let (origin2, sid2) = (src.origin.clone(), src.source_id.clone());
    let toggle_cb = hooks.toggle_source;
    let remove_cb = hooks.remove_source;
    let remove_btn = Button::new(i18n::sources_remove())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| remove_cb(s, origin2.clone(), sid2.clone()))
        .build(kit);

    let mut row_el = source_list_row(
        p,
        kit,
        SourceRowSpec {
            row_key: format!("src-card-{}", src.source_id),
            switch_key: format!("src-toggle-{}", src.source_id),
            glyph: &icons::EXTERNAL,
            title: src.name.clone(),
            subtitle: src.descriptor_url.clone(),
            count,
            enabled,
            on_toggle: Box::new(move |s: &mut S| {
                toggle_cb(s, origin.clone(), sid.clone(), !enabled);
            }),
            action_slot: remove_btn,
        },
    );

    if has_update {
        let rev_origin = src.origin.clone();
        let rev_sid = src.source_id.clone();
        let rev_cb = hooks.review_source_update;
        let review_strip = row()
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .radius(radius::SM)
            .fill(p.warn_soft)
            .border(1.0, p.warn.alpha(0.45))
            .child(icon(&icons::ALERT, 13.0).color(p.warn))
            .child(
                text(i18n::settings_sources_update_banner(&src.name))
                    .font(type_::LABEL)
                    .color(p.warn)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                Button::new(i18n::settings_sources_review_update_btn())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| rev_cb(s, &rev_origin, &rev_sid))
                    .build(kit),
            );
        row_el = col().w_full().gap(6.0).child(row_el).child(review_strip);
    }
    row_el
}

/// Modal prompting the user to review and approve newly requested custom-source origins.
pub(crate) fn source_update_modal<S: 'static>(
    ui: &SettingsUiState,
    p: &Palette,
    kit: &Kit,
    hooks: SourcesHooks<S>,
) -> Option<El> {
    let update = ui.active_source_update.as_ref()?;
    let approve = hooks.approve_source_update;
    let keep = hooks.keep_current_source_origins;

    let added_box = origin_diff_box(
        i18n::settings_sources_update_added_kicker(),
        &update.added_origins(),
        "+ ",
        p.warn,
        p.warn_soft,
        p.warn.alpha(0.45),
        p,
    );
    let prev = update.previous_origins();

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::settings_sources_update_modal_title())
                .font(KICKER)
                .color(p.warn),
        )
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text(update.next_name.clone())
                        .font(CARD_TITLE)
                        .color(p.text),
                )
                .child(
                    text(update.descriptor_url.clone())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .truncate(),
                ),
        )
        .child(
            text(i18n::settings_sources_update_modal_body())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(added_box);

    if !prev.is_empty() {
        card = card.child(origin_diff_box(
            i18n::settings_sources_update_previous_kicker(),
            &prev,
            "",
            p.text_muted,
            p.sunken,
            p.border,
            p,
        ));
    }

    let mut approve_btn = Button::new(i18n::settings_sources_update_approve())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| approve(s));
    if ui.add_source_busy {
        approve_btn = approve_btn.state(KitState::Disabled);
    }

    card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::settings_sources_update_keep())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| keep(s))
            .build(kit),
        approve_btn.build(kit),
    ]));

    Some(ui_kit::modal_backdrop(
        "source-origin-review-modal",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| keep(s))),
    ))
}

fn origin_diff_box(
    kicker: &str,
    origins: &[&str],
    prefix: &str,
    fg: rune::Color,
    fill: rune::Color,
    border: rune::Color,
    p: &Palette,
) -> El {
    let mut box_el = col()
        .w_full()
        .padding(10.0)
        .gap(4.0)
        .radius(radius::SM)
        .fill(fill)
        .border(1.0, border)
        .child(text(kicker.to_owned()).font(KICKER).color(p.text_subtle));
    for origin in origins {
        box_el = box_el.child(
            text(format!("{prefix}{origin}"))
                .font(MICRO_MONO)
                .color(fg)
                .w_full()
                .truncate(),
        );
    }
    box_el
}
