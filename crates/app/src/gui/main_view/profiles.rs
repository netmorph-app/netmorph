// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Profiles": the tree of groups and profiles on the left, on the
//! right the editor with the log area below it, or the overview of a group
//! or of several selected items.
//!
//! The tree takes clicks with Ctrl and Shift, dragging of the selection,
//! a context menu per row and the keys F2, Delete, Ctrl+C, Ctrl+V, the
//! arrow keys and Escape.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, Entity,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use netmorph_core::profile::{ItemId, ProfileGroup};
use netmorph_i18n::tr;
use netmorph_ui::{
    Detail, DropTarget, PasteTarget, ProfileList, RowKind, SelectMode, SortOrder, TreeRow,
    filter_kinds,
};

use super::MainView;
use crate::gui::text_input::text_input;

/// Width of the profile column, in logical pixels.
pub(super) const PROFILE_COLUMN_WIDTH: f32 = 260.;

/// Indentation per level of the tree, in logical pixels.
const INDENT: f32 = 20.;

/// Where dragged items would go, shown while dragging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DropHint {
    /// Row under the pointer, `None` for the free space below the rows.
    row: Option<ItemId>,
    /// What dropping does.
    target: DropTarget,
    /// Whether the line is drawn below the row rather than above it.
    below: bool,
}

/// A group or profile being dragged, and the view that follows the pointer.
#[derive(Clone)]
struct DraggedItem {
    id: ItemId,
    label: SharedString,
}

impl Render for DraggedItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .opacity(0.85)
            .child(self.label.clone())
    }
}

/// What the context menu of a row does.
#[derive(Debug, Clone, Copy)]
enum ItemAction {
    Activate,
    Rename,
    Duplicate,
    Copy,
    Paste,
    MoveTo(Option<ItemId>),
    Export,
    Delete,
}

/// Every group with its path, for "Move to".
fn group_targets(groups: &[ProfileGroup], path: &str, out: &mut Vec<(ItemId, String)>) {
    for group in groups {
        let label = if path.is_empty() {
            group.name.clone()
        } else {
            format!("{path} / {}", group.name)
        };
        out.push((group.id, label.clone()));
        group_targets(&group.groups, &label, out);
    }
}

/// Where dropping below the middle of a profile row goes: before the next
/// row of the same group, or at the end of the group.
fn target_after(rows: &[TreeRow], index: usize) -> DropTarget {
    let row = &rows[index];
    match rows[index + 1..]
        .iter()
        .find(|next| next.depth <= row.depth)
    {
        Some(next) if next.depth == row.depth && next.parent == row.parent => {
            DropTarget::Before(next.id)
        }
        _ => row.parent.map_or(DropTarget::TopLevel, DropTarget::Into),
    }
}

/// The text of the clipboard, if it holds text.
fn clipboard_text(cx: &App) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

impl MainView {
    fn item_action(&mut self, id: ItemId, action: ItemAction, cx: &mut Context<Self>) {
        match action {
            ItemAction::Activate => {
                self.state.activate_profile(id);
            }
            ItemAction::Rename => self.state.request_rename(id),
            ItemAction::Duplicate => self.state.request_copy(id),
            ItemAction::Copy => self.state.copy_item(id),
            ItemAction::Paste => {
                if let Some(text) = clipboard_text(cx) {
                    self.state.request_select(id);
                    self.state.paste(&text, PasteTarget::Tree);
                }
            }
            ItemAction::MoveTo(group) => self.state.move_to(id, group),
            ItemAction::Export => self.state.export_item(id),
            ItemAction::Delete => self.state.request_delete(id),
        }
        self.flush(cx);
    }

    /// The keys of the tree.
    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let control = keystroke.modifiers.control;
        if self.state.renaming_group().is_some() {
            // The keys belong to the field with the name.
            if keystroke.key == "escape" {
                self.state.cancel_rename_group();
                self.tree_focus.focus(window, cx);
                cx.stop_propagation();
                self.flush(cx);
            }
            return;
        }
        match (keystroke.key.as_str(), control) {
            ("f2", false) => self.state.rename_selection(),
            ("delete", false) => self.state.delete_selection(),
            ("c", true) => self.state.copy_selection(),
            ("v", true) => {
                if let Some(text) = clipboard_text(cx) {
                    self.state.paste(&text, PasteTarget::Tree);
                }
            }
            ("up", false) => self.state.select_neighbour(-1),
            ("down", false) => self.state.select_neighbour(1),
            ("left", false) => self.state.expand_selection(false),
            ("right", false) => self.state.expand_selection(true),
            _ => return,
        }
        cx.stop_propagation();
        self.flush(cx);
    }

    /// The pointer moves over a row while dragging.
    fn drag_over_row(
        &mut self,
        row: ItemId,
        is_group: bool,
        after: DropTarget,
        event: &DragMoveEvent<DraggedItem>,
        cx: &mut Context<Self>,
    ) {
        let bounds = event.bounds;
        if !bounds.contains(&event.event.position) {
            return;
        }
        let height = f32::from(bounds.size.height).max(1.);
        let part = f32::from(event.event.position.y - bounds.origin.y) / height;
        let (target, below) = if is_group {
            if part < 0.25 {
                (DropTarget::Before(row), false)
            } else {
                (DropTarget::Into(row), false)
            }
        } else if part < 0.5 {
            (DropTarget::Before(row), false)
        } else {
            (after, true)
        };
        self.set_drop_hint(
            DropHint {
                row: Some(row),
                target,
                below,
            },
            cx,
        );
    }

    fn set_drop_hint(&mut self, hint: DropHint, cx: &mut Context<Self>) {
        if self.drop_hint != Some(hint) {
            self.drop_hint = Some(hint);
            cx.notify();
        }
    }

    pub(super) fn render_profiles_area(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = match self.state.detail() {
            Detail::Group(group) => self.render_group_overview(group, cx),
            Detail::Several => self.render_selection_overview(cx),
            Detail::Editor | Detail::Nothing => self.render_editor(window, cx),
        };
        let right = if self.state.log().is_open() {
            v_resizable("editor-and-log")
                .child(resizable_panel().child(detail))
                .child(
                    resizable_panel()
                        .size(px(180.))
                        .size_range(px(80.)..px(600.))
                        .child(self.render_log(cx)),
                )
                .into_any_element()
        } else {
            detail
        };
        h_flex()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(self.render_profile_column(cx))
            .child(div().flex_1().h_full().min_w_0().child(right))
            .into_any_element()
    }

    fn render_profile_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let profiles = self.state.profiles();
        let rows = profiles.rows();
        let entity = cx.entity();
        let dragging = cx.has_active_drag();
        let hint = self.drop_hint.filter(|_| dragging);

        let mut targets = Vec::new();
        if let Some(document) = profiles.document() {
            group_targets(&document.groups, "", &mut targets);
        }

        let items: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let after = target_after(&rows, index);
                self.render_tree_row(row, index, after, hint, &targets, &entity, cx)
            })
            .collect();

        let empty_text = if !profiles.is_loaded() {
            Some(tr!("profiles.waiting-for-the-service"))
        } else if profiles.is_empty() {
            Some(tr!("profiles.no-profiles-yet"))
        } else if items.is_empty() {
            Some(tr!("profiles.no-profile-matches-the-search"))
        } else {
            None
        };
        let can_add = self.state.service_connected() && profiles.is_loaded();
        let top_level_hint = hint.is_some_and(|hint| hint.row.is_none());

        v_flex()
            .flex_none()
            .w(px(PROFILE_COLUMN_WIDTH))
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(text_input(&self.search_input).small().cleanable(true)),
                    )
                    .child(self.render_view_menu(profiles, cx))
                    .child(self.render_file_menu(profiles, can_add, cx)),
            )
            .child(
                v_flex()
                    .id("profiles")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .overflow_y_scroll()
                    .track_focus(&self.tree_focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.tree_key(event, window, cx);
                    }))
                    .on_drop(cx.listener(|this, drag: &DraggedItem, _, cx| {
                        let target = this
                            .drop_hint
                            .take()
                            .map_or(DropTarget::TopLevel, |hint| hint.target);
                        this.state.drop_items(drag.id, target);
                        this.flush(cx);
                    }))
                    .children(items)
                    .children(empty_text.map(|text| {
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(text)
                    }))
                    // The free space below the rows: dropping there moves to
                    // the top level, a click there clears the selection.
                    .child(
                        div()
                            .id("profiles-free")
                            .flex_1()
                            .min_h(px(24.))
                            .w_full()
                            .rounded(px(4.))
                            .when(top_level_hint, |free| free.bg(theme.tokens.drop_target))
                            .on_drag_move(cx.listener(
                                |this, event: &DragMoveEvent<DraggedItem>, _, cx| {
                                    if event.bounds.contains(&event.event.position) {
                                        this.set_drop_hint(
                                            DropHint {
                                                row: None,
                                                target: DropTarget::TopLevel,
                                                below: false,
                                            },
                                            cx,
                                        );
                                    }
                                },
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.tree_focus.focus(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("add-profile")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .label(tr!("common.profile"))
                            .tooltip(tr!("profiles.add-an-empty-profile-to"))
                            .disabled(!can_add)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.request_new();
                                this.flush(cx);
                            })),
                    )
                    .child(
                        Button::new("add-group")
                            .ghost()
                            .small()
                            .icon(IconName::Folder)
                            .label(tr!("common.group"))
                            .tooltip(tr!("profiles.add-a-group-to-the"))
                            .disabled(!can_add)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.request_new_group();
                                this.flush(cx);
                            })),
                    )
                    .child(
                        Button::new("add-current")
                            .ghost()
                            .small()
                            .icon(IconName::Download)
                            .label(tr!("profiles.current"))
                            .tooltip(tr!("profiles.add-a-profile-with-the"))
                            .loading(self.state.is_capturing())
                            .disabled(!can_add || self.state.is_capturing())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.request_new_from_current();
                                this.flush(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Import and export of profiles.
    fn render_file_menu(
        &self,
        profiles: &ProfileList,
        can_import: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let has_items = !profiles.is_empty();
        let has_selection = !profiles.selection().is_empty();
        Button::new("tree-file")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .tooltip(tr!("profiles.import-and-export"))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, action: fn(&mut Self, &mut Context<Self>)| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            action(this, cx);
                            this.flush(cx);
                        });
                    })
                };
                menu.item(
                    item(tr!("common.import-dialog"), |this, _| {
                        this.state.request_import()
                    })
                    .disabled(!can_import),
                )
                .separator()
                .item(
                    item(tr!("profiles.export-selection"), |this, _| {
                        this.state.export_selection()
                    })
                    .disabled(!has_selection),
                )
                .item(
                    item(tr!("profiles.export-all"), |this, _| {
                        this.state.export_all()
                    })
                    .disabled(!has_items),
                )
            })
            .into_any_element()
    }

    /// Sorting and filter of the tree.
    fn render_view_menu(&self, profiles: &ProfileList, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let sort = profiles.sort();
        let filter: Vec<&'static str> = profiles.filter().iter().copied().collect();
        // Only the kinds count here; the search shows in its own field.
        let filtered = !profiles.filter().is_empty();
        Button::new("tree-view")
            .ghost()
            .small()
            .icon(IconName::SortAscending)
            .when(filtered, |button| button.primary())
            .tooltip(tr!("profiles.sorting-and-filter"))
            .dropdown_menu(move |menu, window, cx| {
                let mut menu = menu.label(tr!("profiles.sort-by"));
                for order in SortOrder::ALL {
                    let entity = entity.clone();
                    menu = menu.item(
                        PopupMenuItem::new(order.label())
                            .checked(order == sort)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.state.set_sort(order);
                                    this.flush(cx);
                                });
                            }),
                    );
                }
                let filter = filter.clone();
                let filter_entity = entity.clone();
                menu = menu.separator().submenu(
                    tr!("profiles.only-profiles-with"),
                    window,
                    cx,
                    move |mut menu, _, _| {
                        for (kind, label) in filter_kinds() {
                            let entity = filter_entity.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(filter.contains(&kind))
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.state.toggle_filter(kind);
                                            this.flush(cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    },
                );
                let clear = entity.clone();
                menu.item(
                    PopupMenuItem::new(tr!("profiles.clear-filter"))
                        .disabled(!filtered)
                        .on_click(move |_, _, cx| {
                            clear.update(cx, |this, cx| {
                                this.state.clear_filter();
                                this.flush(cx);
                            });
                        }),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tree_row(
        &self,
        row: &TreeRow,
        index: usize,
        after: DropTarget,
        hint: Option<DropHint>,
        targets: &[(ItemId, String)],
        entity: &Entity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.id;
        let is_group = row.is_group();
        let profiles = self.state.profiles();
        let selected = profiles.is_selected(id);
        let renaming = self.state.renaming_group() == Some(id);
        let active = self.state.active_profile() == Some(id);
        let name = SharedString::from(row.name.clone());

        let content = match row.kind {
            RowKind::Group {
                expanded,
                profiles: count,
            } => h_flex()
                .w_full()
                .gap_1()
                .items_center()
                .child(
                    Button::new(("group-expand", index))
                        .ghost()
                        .xsmall()
                        .icon(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.state.set_expanded(id, !expanded);
                            this.flush(cx);
                        })),
                )
                .child(div().flex_none().text_color(theme.muted_foreground).child(
                    gpui_kit::component::Icon::new(if expanded {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    }),
                ))
                .child(if renaming {
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_input(&self.group_name_input).xsmall())
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(name.clone()))
                        .into_any_element()
                })
                .children(row.central.then(|| {
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(gpui_kit::component::Icon::new(IconName::Lock).xsmall())
                }))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(count.to_string()),
                ),
            RowKind::Profile => h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().child(Label::new(name.clone())))
                .children(
                    (row.central || self.state.administration().locks(id)).then(|| {
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(gpui_kit::component::Icon::new(IconName::Lock).xsmall())
                    }),
                )
                .children(row.automatic.then(|| {
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(gpui_kit::component::Icon::new(IconName::Zap).xsmall())
                }))
                .children(active.then(|| {
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.success)
                        .child(tr!("common.active"))
                })),
        };

        let hint_here = hint.filter(|hint| hint.row == Some(id));
        let central = row.central;
        let tooltip = if is_group {
            central.then(|| tr!("common.provided-centrally-read-only").to_owned())
        } else {
            self.state.profile_tooltip(id)
        };
        let menu_entity = entity.clone();
        let lock_entity = entity.clone();
        let move_targets: Vec<(Option<ItemId>, String, bool)> =
            std::iter::once((None, tr!("profiles.top-level").to_owned()))
                .chain(
                    targets
                        .iter()
                        .map(|(group, label)| (Some(*group), label.clone())),
                )
                .map(|(group, label)| {
                    let allowed = self.state.can_move_to(id, group);
                    (group, label, allowed)
                })
                .collect();
        let has_profiles = profiles.has_profiles();
        // Only the administrator sees the entry. A central profile cannot be
        // changed anyway.
        let lock_entry = (!is_group && !central && self.state.administration().is_unlocked())
            .then(|| self.state.administration().locks(id));

        div()
            .id(("tree-row", index))
            .w_full()
            .pl(px(INDENT * row.depth as f32))
            .relative()
            .when_some(hint_here, |row, hint| match hint.target {
                DropTarget::Into(_) => row.bg(theme.tokens.drop_target).rounded(px(4.)),
                _ => row.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(theme.primary)
                        .map(|line| {
                            if hint.below {
                                line.bottom_0()
                            } else {
                                line.top_0()
                            }
                        }),
                ),
            })
            .when_some(tooltip, |row, text| {
                row.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            })
            .on_drag(
                DraggedItem {
                    id,
                    label: if selected && profiles.selection().len() > 1 {
                        tr!("profiles.items", count = profiles.selection().len()).into()
                    } else {
                        name.clone()
                    },
                },
                |drag, _, _, cx| {
                    cx.stop_propagation();
                    let drag = drag.clone();
                    cx.new(|_| drag)
                },
            )
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedItem>, _, cx| {
                    this.drag_over_row(id, is_group, after, event, cx);
                }),
            )
            .child(
                ListItem::new(("tree-item", index))
                    .selected(selected)
                    .py(px(2.))
                    .child(content)
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.tree_focus.focus(window, cx);
                        let modifiers = event.modifiers();
                        let mode = if modifiers.shift {
                            SelectMode::Range
                        } else if modifiers.control {
                            SelectMode::Toggle
                        } else {
                            SelectMode::Single
                        };
                        this.state.request_select_with(id, mode);
                        if is_group && event.click_count() == 2 && mode == SelectMode::Single {
                            this.state.set_expanded(id, !this.is_expanded(id));
                        }
                        this.flush(cx);
                    })),
            )
            .context_menu(move |menu, window, cx| {
                let item = |label: &str, action: ItemAction| {
                    let entity = menu_entity.clone();
                    PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.item_action(id, action, cx));
                    })
                };
                let menu = if is_group {
                    menu
                } else {
                    menu.item(item(tr!("common.activate"), ItemAction::Activate))
                        .separator()
                };
                let menu = menu
                    .item(item(tr!("common.rename"), ItemAction::Rename).disabled(central))
                    .when(!is_group, |menu| {
                        menu.item(item(tr!("common.duplicate"), ItemAction::Duplicate))
                    })
                    .item(
                        item(tr!("common.copy"), ItemAction::Copy)
                            .disabled(is_group && !has_profiles),
                    )
                    .item(item(tr!("profiles.paste"), ItemAction::Paste).disabled(central));
                let targets = move_targets.clone();
                let move_entity = menu_entity.clone();
                menu.submenu(
                    tr!("profiles.move-to"),
                    window,
                    cx,
                    move |mut menu, _, _| {
                        for (group, label, allowed) in &targets {
                            let entity = move_entity.clone();
                            let group = *group;
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .disabled(!allowed)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.item_action(id, ItemAction::MoveTo(group), cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    },
                )
                .item(item(tr!("common.export-dialog"), ItemAction::Export))
                .when_some(lock_entry, |menu, locked| {
                    let entity = lock_entity.clone();
                    let label = if locked {
                        tr!("profiles.unlock-profile")
                    } else {
                        tr!("profiles.lock-profile")
                    };
                    menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.state.set_profile_locked(id, !locked);
                            this.flush(cx);
                        });
                    }))
                })
                .separator()
                .item(
                    item(tr!("common.delete"), ItemAction::Delete)
                        .danger()
                        .disabled(central),
                )
            })
            .into_any_element()
    }

    fn is_expanded(&self, id: ItemId) -> bool {
        !self.state.profiles().collapsed().contains(&id)
    }
}
