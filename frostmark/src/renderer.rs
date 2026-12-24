//
// Original code by: Mrmayman <navneetkrishna22@gmail.com>
// https://github.com/Mrmayman/frostmark
//

use cosmic::iced::{Element, Font, Length, Padding, widget};
use markup5ever_rcdom::{Node, NodeData};

use crate::{
    structs::{
        ChildAlignment, ChildDataFlags, ImageInfo, MarkWidget, RenderedSpan, UpdateMsg,
        UpdateMsgKind,
    },
    widgets::{link_text, underline},
};
use widgets::{CodeBlock, SelectableRich, SelectionArea};

use super::structs::ChildData;

pub(crate) mod mermaid;
mod ruby;
mod table;
pub(crate) mod typst;

const COPY_ICON_BYTES: &[u8] =
    include_bytes!("../../resources/icons/bundled/edit-copy-symbolic.svg");

/// Space above and below a paragraph
const PARAGRAPH_PADDING: f32 = 4.0;

// Add everything to one place
pub trait ValidTheme:
    widget::button::Catalog
    + widget::text::Catalog
    + widget::rule::Catalog
    + widgets::text_editor::Catalog
    + widget::checkbox::Catalog
    + cosmic::widget::svg::Catalog
    + cosmic::widget::aspect_ratio::Catalog
{
}

impl<T> ValidTheme for T where
    T: widget::button::Catalog
        + widget::text::Catalog
        + widget::rule::Catalog
        + widgets::text_editor::Catalog
        + widget::checkbox::Catalog
        + cosmic::widget::svg::Catalog
        + cosmic::widget::aspect_ratio::Catalog
{
}

impl<'a, M: Clone + 'static, T: ValidTheme + 'a> MarkWidget<'a, M, T> {
    pub(crate) fn traverse_node(&mut self, node: &Node, data: ChildData) -> RenderedSpan<'a, M, T> {
        match &node.data {
            markup5ever_rcdom::NodeData::Document => self.render_children(node, data),

            markup5ever_rcdom::NodeData::Text { contents } => {
                fn calc_size(text_size: f32, scaling: f32, factor: f32) -> f32 {
                    text_size * (1.0 + ((scaling - 1.0) * factor))
                }

                let text = contents.borrow();
                let weight = data.heading_weight;
                let scaling = match weight {
                    1 => 1.8,
                    2 => 1.5,
                    3 => 1.25,
                    4 => 1.0,
                    5 => 0.875,
                    6 => 0.75,
                    7 => 0.625,
                    _ => 1.0,
                };
                let size = calc_size(self.text_size, scaling, self.heading_scale);

                if data.flags.contains(ChildDataFlags::MONOSPACE) {
                    self.codeblock(
                        text.to_string(),
                        size,
                        !data.flags.contains(ChildDataFlags::KEEP_WHITESPACE),
                    )
                } else {
                    let mut t =
                        widget::span(if data.flags.contains(ChildDataFlags::KEEP_WHITESPACE) {
                            text.to_string()
                        } else {
                            clean_whitespace(&text)
                        })
                        .size(size);

                    RenderedSpan::Spans(vec![{
                        t = t.font({
                            let mut f = self.font;

                            let heading_weight = match data.heading_weight {
                                1 => cosmic::iced::font::Weight::Semibold,
                                2 => cosmic::iced::font::Weight::Medium,
                                3 => cosmic::iced::font::Weight::Medium,
                                4 => cosmic::iced::font::Weight::Medium,
                                5 => cosmic::iced::font::Weight::Medium,
                                6 => cosmic::iced::font::Weight::Medium,
                                _ => self.font.weight,
                            };

                            if data.flags.contains(ChildDataFlags::BOLD) {
                                f.weight = cosmic::iced::font::Weight::Bold;
                            } else if (1..=6).contains(&data.heading_weight) {
                                f.weight = heading_weight;
                            }

                            if data.flags.contains(ChildDataFlags::ITALIC) {
                                f.style = cosmic::iced::font::Style::Italic;
                            }
                            f
                        });
                        if data.flags.contains(ChildDataFlags::STRIKETHROUGH) {
                            t = t.strikethrough(true);
                        }
                        if data.flags.contains(ChildDataFlags::UNDERLINE) {
                            t = t.underline(true);
                        }
                        if data.flags.contains(ChildDataFlags::HIGHLIGHT) {
                            let highlight_color = self
                                .style
                                .and_then(|n| n.highlight_color)
                                .unwrap_or_else(|| {
                                    cosmic::iced::Color::from_rgb8(0xF7, 0xD8, 0x4B)
                                });
                            t = t.background(highlight_color);
                        }
                        t
                    }])
                }
            }
            markup5ever_rcdom::NodeData::Element { name, attrs, .. } => {
                self.render_html_inner(name, attrs, node, data)
            }
            _ => RenderedSpan::None,
        }
    }

    fn render_html_inner(
        &mut self,
        name: &html5ever::QualName,
        attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>,
        node: &Node,
        mut data: ChildData,
    ) -> RenderedSpan<'a, M, T> {
        let name = name.local.to_string();
        let attrs = attrs.borrow();

        let block_element = is_block_element(node);
        if block_element {
            alignment_read(&mut data, &attrs);
            auto_rtl(&mut data, node);
        }

        let e = match name.as_str() {
            "span" | "kbd" => {
                // Inline: let the surrounding block align the whole line.
                data.alignment = None;
                self.render_children(node, data)
            }
            "summary" | "html" | "body" | "div" | "thead" | "tbody" | "tfoot" => {
                self.render_children(node, data)
            }
            "center" => {
                data.alignment = Some(ChildAlignment::Center);
                // Explicit, so child blocks keep it instead of re-detecting.
                data.alignment_forced = true;
                self.render_children(node, data)
            }
            "pre" => widget::column![
                self.render_children(node, data.insert(ChildDataFlags::KEEP_WHITESPACE))
                    .render()
            ]
            .padding(Padding::default().top(8.0).bottom(8.0))
            .into(),

            "p" => widget::column![self.render_children(node, data).render()]
                .padding(
                    Padding::default()
                        .top(PARAGRAPH_PADDING)
                        .bottom(PARAGRAPH_PADDING),
                )
                .into(),

            "h1" => padded_heading(self.render_children(node, data.heading(1)), 10.0),
            "h2" => padded_heading(self.render_children(node, data.heading(2)), 8.0),
            "h3" => padded_heading(self.render_children(node, data.heading(3)), 6.0),
            "h4" => padded_heading(self.render_children(node, data.heading(4)), 4.0),
            "h5" => padded_heading(self.render_children(node, data.heading(5)), 3.0),
            "h6" => padded_heading(self.render_children(node, data.heading(6)), 3.0),
            "sub" => {
                data.alignment = None;
                self.render_children(node, data.heading(7))
            }
            "sup" => RenderedSpan::Spans(vec![
                widget::span(to_superscript(&extract_text(node))).size(self.text_size),
            ]),
            "rt" => {
                data.alignment = None;
                self.render_children(node, data.heading(7).insert(ChildDataFlags::INSIDE_RUBY))
            }

            "blockquote" => {
                let rtl = data.rtl;
                let content = self.render_children(node, data).render();
                let bar = widget::rule::vertical(3);

                if rtl {
                    // Quote bar on the right, text flowing right-to-left.
                    widget::stack!(
                        widget::row![content, widget::space().width(25)],
                        widget::container(bar)
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(cosmic::iced::Alignment::End)
                    )
                    .into()
                } else {
                    widget::stack!(widget::row![widget::space().width(25), content], bar).into()
                }
            }

            "b" | "strong" => {
                data.alignment = None;
                self.render_children(node, data.insert(ChildDataFlags::BOLD))
            }
            "em" | "i" => {
                data.alignment = None;
                self.render_children(node, data.insert(ChildDataFlags::ITALIC))
            }
            "u" => {
                data.alignment = None;
                self.render_children(node, data.insert(ChildDataFlags::UNDERLINE))
            }
            "del" | "s" | "strike" => {
                data.alignment = None;
                self.render_children(node, data.insert(ChildDataFlags::STRIKETHROUGH))
            }
            "code" => {
                data.alignment = None;
                self.current_code_language = get_attr(&attrs, "class")
                    .and_then(|c| c.strip_prefix("language-"))
                    .map(str::to_owned);

                let result = match self.current_code_language.as_deref() {
                    Some("typ" | "typst") => self.draw_typst(&extract_text(node)),
                    Some("mermaid" | "mmd") => self.draw_mermaid(&extract_text(node)),
                    _ => self.render_children(node, data.insert(ChildDataFlags::MONOSPACE)),
                };

                self.current_code_language = None;
                result
            }
            "mark" => {
                data.alignment = None;
                self.render_children(node, data.insert(ChildDataFlags::HIGHLIGHT))
            }

            "details" => self.draw_details(node, data),
            "a" => self.draw_link(node, &attrs, data),
            "img" => self.draw_image(&attrs),

            "br" => {
                if data.flags.contains(ChildDataFlags::INSIDE_RUBY) {
                    RenderedSpan::None
                } else {
                    RenderedSpan::Spans(vec![widget::span("\n").size(self.text_size)])
                }
            }
            "hr" => widget::column![widget::rule::horizontal(1)]
                .padding(Padding::default().top(8).bottom(8))
                .into(),
            "head" | "title" | "meta" | "rtc" | "rp" | "rb" => RenderedSpan::None,

            "input" => match get_attr(&attrs, "type").unwrap_or("text") {
                "checkbox" => {
                    let checked = attrs.iter().any(|attr| &*attr.name.local == "checked");
                    let id = self.current_checkbox_id;
                    self.current_checkbox_id += 1;

                    let mut checkbox = widget::checkbox(checked);
                    if let Some(on_toggle) = self.fn_toggling_checkbox.clone() {
                        checkbox = checkbox.on_toggle(move |value| on_toggle(id, value));
                    }

                    let line_height = self.text_size * 1.4;
                    widget::row![checkbox.size(self.text_size)]
                        .height(line_height)
                        .align_y(cosmic::iced::Alignment::Center)
                        .into()
                }
                kind => RenderedSpan::Spans(vec![
                    widget::span(format!("<input type={kind} (TODO)>")).font(Font {
                        weight: cosmic::iced::font::Weight::Bold,
                        ..self.font
                    }),
                ]),
            },

            "ul" => {
                data.li_ordered_number = None;
                let rtl = data.rtl;
                // The whole list follows one direction, so items don't
                // re-detect it and end up on the other side of the padding.
                data.direction_forced = true;
                let padding = if rtl {
                    Padding::default().right(20)
                } else {
                    Padding::default().left(20)
                };
                widget::column![self.render_children(node, data).render()]
                    .padding(padding)
                    .into()
            }
            "ol" => {
                let start = get_attr_num(&attrs, "start").unwrap_or(1.0) as usize;
                let rtl = data.rtl;
                // The whole list follows one direction (see "ul").
                data.direction_forced = true;
                let padding = if rtl {
                    Padding::default().right(20)
                } else {
                    Padding::default().left(20)
                };
                widget::column![
                    self.render_children(node, data.ordered_from(start))
                        .render()
                ]
                .padding(padding)
                .into()
            }
            "li" => {
                let scaling = match data.heading_weight {
                    1 => 1.8,
                    2 => 1.5,
                    3 => 1.25,
                    4 => 1.15,
                    5 => 0.875,
                    6 => 0.75,
                    7 => 0.625,
                    _ => 1.0,
                };
                let size = self.text_size * (1.0 + ((scaling - 1.0) * self.heading_scale));

                if is_task_item(node) {
                    self.render_children(node, data).render().into()
                } else {
                    let rtl = data.rtl;

                    // Right-to-left lists put the marker after the text so it
                    // lands on the right edge of the line, with the gap on the
                    // side of the text.
                    let bullet = if let Some(num) = data.li_ordered_number {
                        format!("{}{num}. ", if rtl { " " } else { "" })
                    } else if rtl {
                        " - ".to_string()
                    } else {
                        "- ".to_string()
                    };
                    let content = self.render_children(node, data).render();

                    // Items separated by blank lines contain paragraphs. Move the
                    // marker down as much as their text, to keep both on one line.
                    let top = if starts_with_paragraph(node) {
                        PARAGRAPH_PADDING
                    } else {
                        0.0
                    };
                    let align_marker = |marker: Element<'a, M, T>| {
                        widget::container(marker).padding(Padding::default().top(top))
                    };

                    if rtl {
                        // Not selectable: texts are copied in the order they
                        // appear here, so the marker would end up after its item.
                        let bullet = widget::text(bullet).size(size).font(self.font);
                        widget::row![content, align_marker(bullet.into())].into()
                    } else {
                        let bullet = widget::span(bullet).size(size).font(self.font);
                        let bullet = SelectableRich::new(vec![bullet]);
                        widget::row![align_marker(bullet.into()), content].into()
                    }
                }
            }

            "ruby" => self.draw_ruby(node, data),
            "table" => self.draw_table(node, data),
            _ => RenderedSpan::Spans(vec![widget::span(format!("<{name} (TODO)>")).font(Font {
                weight: cosmic::iced::font::Weight::Bold,
                ..self.font
            })]),
        };

        if let (true, Some(align)) = (block_element, data.alignment) {
            let align: cosmic::iced::Alignment = align.into();
            widget::column![e.render()]
                .width(Length::Fill)
                .align_x(align)
                .into()
        } else {
            e
        }
    }

    fn draw_details(&mut self, node: &Node, data: ChildData) -> RenderedSpan<'a, M, T> {
        let e = if let (Some(update), Some(state)) = (
            self.fn_update.clone(),
            self.state
                .dropdown_state
                .get(&self.current_dropdown_id)
                .copied(),
        ) {
            let summary = self.get_summary_elements(node, data);
            let regular_children =
                self.render_children(node, data.insert(ChildDataFlags::SKIP_SUMMARY));

            let umsg = UpdateMsg {
                kind: UpdateMsgKind::DetailsToggle(self.current_dropdown_id, !state),
            };

            let link = if let RenderedSpan::Spans(n) = summary {
                RenderedSpan::Spans(
                    n.into_iter()
                        .map(|n| n.link(update(umsg.clone())).underline(true))
                        .collect(),
                )
                .render()
            } else {
                widget::mouse_area(underline(summary.render()))
                    .on_press(update(umsg))
                    .into()
            };

            widget::stack![
                widget::column![link]
                    .push(state.then_some(regular_children.render()))
                    .padding(Padding::default().left(20).bottom(5)),
                widget::column![if state {
                    widget::text("V").size(12)
                } else {
                    widget::text(">").size(14)
                }]
                .push(state.then_some(widget::rule::vertical(1)))
                .spacing(5)
                .padding(Padding::default().left(5).top(if state { 5 } else { 0 })),
            ]
            .into()
        } else {
            widget::column![
                widget::rule::vertical(1),
                self.render_children(node, data).render(),
                widget::rule::horizontal(1),
            ]
            .padding(10)
            .spacing(10)
            .into()
        };
        self.current_dropdown_id += 1;
        e
    }

    fn get_summary_elements(&mut self, node: &Node, data: ChildData) -> RenderedSpan<'a, M, T> {
        node.children
            .borrow()
            .iter()
            .find(|elem| {
                if let NodeData::Element { name, .. } = &elem.data {
                    &*name.local == "summary"
                } else {
                    false
                }
            })
            .map(|n| self.traverse_node(n, data))
            .unwrap_or_default()
    }

    fn draw_image(&self, attrs: &[html5ever::Attribute]) -> RenderedSpan<'a, M, T> {
        if let Some(attr) = attrs.iter().find(|attr| &*attr.name.local == "src") {
            let url = &*attr.value;

            let width = get_attr_num(attrs, "width");
            let height = get_attr_num(attrs, "height");

            if let Some(func) = self.fn_drawing_image.as_deref() {
                let img: RenderedSpan<'a, M, T> = func(ImageInfo { url, width, height }).into();

                // If the img itself carries an align attribute we wrap it
                let align = get_attr(attrs, "align");
                return match align {
                    Some("center") | Some("centre") => widget::column![img.render()]
                        .width(Length::Fill)
                        .align_x(cosmic::iced::Alignment::Center)
                        .into(),
                    Some("right") => widget::column![img.render()]
                        .width(Length::Fill)
                        .align_x(cosmic::iced::Alignment::End)
                        .into(),
                    _ => img,
                };
            }
        }
        // Error, no `src` tag in `<img>`
        RenderedSpan::None
    }

    fn draw_link(
        &mut self,
        node: &Node,
        attrs: &std::cell::Ref<'_, Vec<html5ever::Attribute>>,
        mut data: ChildData,
    ) -> RenderedSpan<'a, M, T> {
        data.alignment = None; // links are inline, don't propagate alignment inward

        let link_col = self
            .style
            .and_then(|n| n.link_color)
            .unwrap_or_else(|| cosmic::iced::Color::from_rgb8(0x5A, 0x6B, 0x9E));

        let children = self.render_children(node, data);

        if let Some(attr) = attrs
            .iter()
            .find(|attr| attr.name.local.to_string().as_str() == "href")
        {
            let url = attr.value.to_string();
            let children_empty = { node.children.borrow().is_empty() };
            let msg = self.fn_clicking_link.as_ref();

            if children_empty {
                RenderedSpan::Spans(vec![
                    link_text(widget::span(url.clone()), url, msg).color(link_col),
                ])
            } else if let RenderedSpan::Spans(n) = children {
                RenderedSpan::Spans(
                    n.into_iter()
                        .map(|n| link_text(n, url.clone(), msg).color(link_col))
                        .collect(),
                )
            } else {
                let children_rendered = children.render();
                if let Some(on_click) = msg {
                    let msg = on_click(url.clone());
                    widget::mouse_area(children_rendered).on_press(msg).into()
                } else {
                    children_rendered.into()
                }
            }
        } else if let RenderedSpan::Spans(n) = children {
            RenderedSpan::Spans(
                n.into_iter()
                    .map(|n| n.underline(true).color(link_col))
                    .collect(),
            )
        } else {
            children.render().into()
        }
    }

    // fn e(_: String) -> M {
    //     // This will never run, don't worry
    //     panic!()
    // }

    fn render_children(&mut self, node: &Node, data: ChildData) -> RenderedSpan<'a, M, T> {
        let children = node.children.borrow();

        let mut column = Vec::new();
        let mut row = RenderedSpan::None;

        let mut skipped_summary = false;
        let original_start = data.li_ordered_number;

        let mut i = 0;
        for item in children.iter() {
            if is_node_useless(item) {
                continue;
            }

            if let NodeData::Element { name, .. } = &item.data
                && !skipped_summary
                && data.flags.contains(ChildDataFlags::SKIP_SUMMARY)
                && &*name.local == "summary"
            {
                // Skip the first <summary> inside <details>
                // as it's already drawn
                skipped_summary = true;
                continue;
            }

            let mut data = data;
            if let Some(base) = original_start {
                data.li_ordered_number = Some(base + i);
            }
            let element = self.traverse_node(item, data);

            if !data.flags.contains(ChildDataFlags::INSIDE_RUBY) && is_block_element(item) {
                if !row.is_empty() {
                    let mut old_row = RenderedSpan::None;
                    std::mem::swap(&mut row, &mut old_row);

                    // apply alignment to flushed inline rows too
                    if let Some(align) = data.alignment {
                        column.push(old_row.render_aligned(Some(align)).into());
                    } else {
                        column.push(old_row);
                    }
                }

                column.push(element);
            } else if data.rtl && !(is_text_span(&row) && is_text_span(&element)) {
                // Rows of widgets (checkboxes, images, ...) are laid out left to
                // right, so in RTL text each new piece goes on the left. Plain
                // text spans stay in logical order: the text shaper handles
                // their direction.
                row = element + row;
            } else {
                row = row + element;
            }

            i += 1;
        }

        if !row.is_empty() {
            if let Some(align) = data.alignment {
                column.push(row.render_aligned(Some(align)).into());
            } else {
                column.push(row);
            }
        }

        let len = column.len();
        let is_empty = column.is_empty() || column.iter().filter(|n| !n.is_empty()).count() == 0;

        if is_empty {
            RenderedSpan::None
        } else if len == 1 {
            column.into_iter().next().unwrap()
        } else {
            widget::column(
                column
                    .into_iter()
                    .filter(|n| !n.is_empty())
                    .map(RenderedSpan::render),
            )
            .spacing(self.paragraph_spacing.unwrap_or(10.0))
            .into()
        }
    }

    fn codeblock(&self, code: String, size: f32, inline: bool) -> RenderedSpan<'a, M, T> {
        if inline {
            return RenderedSpan::Spans(vec![widget::span(code).size(size).font(self.font_mono)]);
        }

        let mut block = CodeBlock::new(code.trim_end_matches('\n'), size, self.font_mono);
        if let Some(language) = &self.current_code_language {
            block = block.highlight(language, self.code_highlight_theme);
        }

        let Some(on_copy) = &self.fn_copying_code else {
            return block.into();
        };

        let copy_btn: Element<'a, M, T> = widget::mouse_area(
            widget::container(
                widget::svg(widget::svg::Handle::from_memory(COPY_ICON_BYTES))
                    .width(16)
                    .height(16),
            )
            .padding(4)
            .width(28)
            .height(28),
        )
        .on_press(on_copy(code))
        .interaction(cosmic::iced::mouse::Interaction::Pointer)
        .into();

        let overlay = widget::row![
            widget::space().width(Length::Fill),
            widget::column![copy_btn, widget::space().height(Length::Fill)]
        ]
        .padding(8);

        widget::stack![block, overlay].into()
    }
}

fn alignment_read(data: &mut ChildData, attrs: &[html5ever::Attribute]) {
    // Explicit HTML text direction: `<p dir="rtl">` and friends. This sets the
    // direction only; the alignment follows it in `auto_rtl` unless an `align`
    // attribute (here or on a parent) says otherwise.
    if let Some(dir) = get_attr(attrs, "dir") {
        if dir.eq_ignore_ascii_case("rtl") {
            data.rtl = true;
            data.direction_forced = true;
        } else if dir.eq_ignore_ascii_case("ltr") {
            data.rtl = false;
            data.direction_forced = true;
        } else if dir.eq_ignore_ascii_case("auto") {
            // Let the element's own text decide, even if a parent forced a direction.
            data.direction_forced = false;
        }
    }

    let Some(align) = get_attr(attrs, "align") else {
        return;
    };

    match align {
        "right" => {
            data.alignment = Some(ChildAlignment::Right);
            data.alignment_forced = true;
        }
        "center" | "centre" => {
            data.alignment = Some(ChildAlignment::Center);
            data.alignment_forced = true;
        }
        "left" => {
            data.alignment = None;
            data.alignment_forced = true;
        }
        _ => {}
    }
}

/// Detects the text direction of a block (like HTML `dir="auto"`) unless it
/// was set explicitly, then right-aligns RTL blocks unless an explicit
/// alignment applies.
///
/// Blocks that don't force a direction recompute it from their own text, so
/// an English paragraph stays left-to-right even inside an Arabic document.
fn auto_rtl(data: &mut ChildData, node: &Node) {
    if !data.direction_forced {
        data.rtl = first_strong_rtl(node) == Some(true);
    }

    if !data.alignment_forced {
        data.alignment = data.rtl.then_some(ChildAlignment::Right);
    }
}

/// Direction of the first strong character under `node`: `Some(true)` for
/// RTL, `Some(false)` for LTR, `None` if there is none.
///
/// Walks the tree and stops at the first strong character, without building
/// the block's text, since this runs for every block on every redraw.
fn first_strong_rtl(node: &Node) -> Option<bool> {
    let mut isolate_depth = 0;
    first_strong_rtl_in(node, &mut isolate_depth)
}

fn first_strong_rtl_in(node: &Node, isolate_depth: &mut usize) -> Option<bool> {
    for child in node.children.borrow().iter() {
        let found = match &child.data {
            NodeData::Text { contents } => strong_direction(&contents.borrow(), isolate_depth),
            NodeData::Element { name, attrs, .. } => {
                // Same exclusions as HTML `dir="auto"`: these don't count
                // towards their parent's direction.
                let skip = matches!(&*name.local, "bdi" | "script" | "style" | "textarea")
                    || get_attr(&attrs.borrow(), "dir").is_some();
                if skip {
                    None
                } else {
                    first_strong_rtl_in(child, isolate_depth)
                }
            }
            _ => None,
        };

        if found.is_some() {
            return found;
        }
    }
    None
}

/// Finds the first strong character in `text`, skipping text inside
/// directional isolates (Unicode bidi rule P2). `isolate_depth` carries over
/// between text nodes, since an isolate can span several of them.
///
/// Returns `Some(true)` for right-to-left, `Some(false)` for left-to-right and
/// `None` if `text` has no strong character. Also used by the PDF export, so
/// both pick the same direction for a block.
pub fn strong_direction(text: &str, isolate_depth: &mut usize) -> Option<bool> {
    for c in text.chars() {
        match c {
            '\u{2066}' | '\u{2067}' | '\u{2068}' => *isolate_depth += 1, // LRI, RLI, FSI
            '\u{2069}' => *isolate_depth = isolate_depth.saturating_sub(1), // PDI
            _ if *isolate_depth > 0 => {}
            '\u{200F}' | '\u{061C}' => return Some(true), // RLM, ALM
            '\u{200E}' => return Some(false),             // LRM
            _ if is_rtl_char(c) => return Some(true),
            _ if c.is_alphabetic() => return Some(false),
            _ => {}
        }
    }
    None
}

fn is_rtl_char(c: char) -> bool {
    c.is_alphabetic()
        && matches!(
            c as u32,
            0x0590..=0x05FF // Hebrew
            | 0x0600..=0x06FF // Arabic
            | 0x0700..=0x074F // Syriac
            | 0x0750..=0x077F // Arabic Supplement
            | 0x0780..=0x07BF // Thaana
            | 0x07C0..=0x07FF // NKo
            | 0x0800..=0x083F // Samaritan
            | 0x0840..=0x085F // Mandaic
            | 0x0860..=0x086F // Syriac Supplement
            | 0x0870..=0x089F // Arabic Extended-B
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB1D..=0xFB4F // Hebrew presentation forms
            | 0xFB50..=0xFDFF // Arabic presentation forms A
            | 0xFE70..=0xFEFF // Arabic presentation forms B
            | 0x10800..=0x10FFF // Historic and minority RTL scripts (Hanifi Rohingya, Yezidi, Garay...)
            | 0x1E800..=0x1EFFF // Mende Kikakui, Adlam, Arabic math letters
        )
}

/// Whether this piece of an inline row is plain text (or nothing), as opposed
/// to a widget such as a checkbox or an image.
fn is_text_span<M, T>(span: &RenderedSpan<'_, M, T>) -> bool {
    matches!(span, RenderedSpan::Spans(_) | RenderedSpan::None)
}

fn get_attr_num(attrs: &[html5ever::Attribute], attr_name: &str) -> Option<f32> {
    get_attr(attrs, attr_name).and_then(|n| n.parse::<f32>().ok())
}

fn get_attr<'a>(attrs: &'a [html5ever::Attribute], attr_name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|attr| {
            let name = &*attr.name.local;
            name == attr_name
        })
        .map(|n| &*n.value)
}

fn is_node_useless(node: &Node) -> bool {
    if let markup5ever_rcdom::NodeData::Text { contents } = &node.data {
        let contents = contents.borrow();
        let contents = contents.to_string();
        contents.trim().is_empty()
    } else {
        false
    }
}

fn is_block_element(node: &Node) -> bool {
    let markup5ever_rcdom::NodeData::Element { name, .. } = &node.data else {
        return false;
    };
    let n: &str = &name.local;

    matches!(
        n,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "canvas"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "noscript"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "tfoot"
            | "ul"
            | "video"
            | "details"
            | "summary" // not really block but acts like it
    )
}

impl<'a, M: Clone + 'static, T: ValidTheme + 'a> From<MarkWidget<'a, M, T>> for Element<'a, M, T> {
    fn from(mut value: MarkWidget<'a, M, T>) -> Self {
        let node = &value.state.dom.document;
        let content = value.traverse_node(node, ChildData::default()).render();

        let Some(selectable) = value.selectable else {
            return content;
        };
        let color = value
            .style
            .and_then(|n| n.selection_color)
            .unwrap_or_else(|| cosmic::iced::Color::from_rgba8(0x5A, 0x6B, 0x9E, 0.4));

        SelectionArea::new(
            selectable.id,
            content,
            value.state.version,
            color,
            selectable.on_focus,
            selectable.on_auto_scroll,
        )
        .into()
    }
}

/// Whether the first thing inside `node` is a `<p>`.
fn starts_with_paragraph(node: &Node) -> bool {
    let children = node.children.borrow();
    let first = children.iter().find(|n| !is_node_useless(n));

    first.is_some_and(|n| matches!(&n.data, NodeData::Element { name, .. } if &*name.local == "p"))
}

/// Whether this `<li>` is a task list item, i.e. starts with a checkbox
/// (directly, or inside its first paragraph for loose lists).
fn is_task_item(node: &Node) -> bool {
    let children = node.children.borrow();
    let Some(first) = children.iter().find(|n| !is_node_useless(n)) else {
        return false;
    };
    let NodeData::Element { name, attrs, .. } = &first.data else {
        return false;
    };

    match &*name.local {
        "input" => get_attr(&attrs.borrow(), "type") == Some("checkbox"),
        "p" => is_task_item(first),
        _ => false,
    }
}

/// Adds vertical breathing room to a heading
fn padded_heading<'a, M: Clone + 'static, T: ValidTheme + 'a>(
    inner: RenderedSpan<'a, M, T>,
    padding: f32,
) -> RenderedSpan<'a, M, T> {
    widget::column![inner.render()]
        .padding(Padding::default().top(padding).bottom(padding))
        .into()
}

fn clean_whitespace(input: &str) -> String {
    let mut s = input.split_whitespace().collect::<Vec<&str>>().join(" ");
    if let Some(last) = input.chars().next_back()
        && last != '\n'
        && last.is_whitespace()
    {
        s.push(last);
    }
    if let Some(first) = input.chars().next()
        && first != '\n'
        && first.is_whitespace()
    {
        s.insert(0, first);
    }
    s
}

fn to_superscript(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            // Digits
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            // Operators
            '+' => '⁺',
            '-' => '⁻',
            '=' => '⁼',
            '(' => '⁽',
            ')' => '⁾',
            // Lowercase letters
            'a' => 'ᵃ',
            'b' => 'ᵇ',
            'c' => 'ᶜ',
            'd' => 'ᵈ',
            'e' => 'ᵉ',
            'f' => 'ᶠ',
            'g' => 'ᵍ',
            'h' => 'ʰ',
            'i' => 'ⁱ',
            'j' => 'ʲ',
            'k' => 'ᵏ',
            'l' => 'ˡ',
            'm' => 'ᵐ',
            'n' => 'ⁿ',
            'o' => 'ᵒ',
            'p' => 'ᵖ',
            'r' => 'ʳ',
            's' => 'ˢ',
            't' => 'ᵗ',
            'u' => 'ᵘ',
            'v' => 'ᵛ',
            'w' => 'ʷ',
            'x' => 'ˣ',
            'y' => 'ʸ',
            'z' => 'ᶻ',
            // Uppercase letters (not all exist in Unicode)
            'A' => 'ᴬ',
            'B' => 'ᴮ',
            'D' => 'ᴰ',
            'E' => 'ᴱ',
            'G' => 'ᴳ',
            'H' => 'ᴴ',
            'I' => 'ᴵ',
            'J' => 'ᴶ',
            'K' => 'ᴷ',
            'L' => 'ᴸ',
            'M' => 'ᴹ',
            'N' => 'ᴺ',
            'O' => 'ᴼ',
            'P' => 'ᴾ',
            'R' => 'ᴿ',
            'T' => 'ᵀ',
            'U' => 'ᵁ',
            'V' => 'ⱽ',
            'W' => 'ᵂ',
            // No Unicode superscript exists for: C F Q S X Y Z (uppercase)
            // and q (lowercase) — these fall through unchanged
            _ => c,
        })
        .collect()
}

fn extract_text(node: &Node) -> String {
    let mut result = String::new();
    for child in node.children.borrow().iter() {
        if let NodeData::Text { contents } = &child.data {
            result.push_str(&contents.borrow());
        } else {
            result.push_str(&extract_text(child));
        }
    }
    result
}
