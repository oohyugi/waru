use super::*;

impl Inspector {
    pub(super) fn preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let image = self.render_image.clone();
        let image_size = if !self.inspect_mode {
            self.live_frame.as_ref().map(|f| (f.width, f.height))
        } else {
            self.snapshot
                .as_ref()
                .and_then(|s| s.screenshot.as_ref().ok())
                .map(|i| (i.value.width, i.value.height))
        };
        let mapping = self.inspect_mode
            && !self.stale
            && self.running.is_none()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.mapping_available());
        let selected = self
            .selected
            .and_then(|id| self.tree()?.nodes.get(id)?.bounds);
        // Assert overlay in Live: boxes are in device pixels, the image may be scaled.
        let live_assert = !self.inspect_mode && self.picking() && self.recording.is_some();
        let overlay_scale = self
            .live_frame
            .as_ref()
            .filter(|f| f.native_width > 0)
            .map_or(1., |f| f.width as f32 / f.native_width as f32);
        let generation = self.action_tree.as_ref().map(|(_, g, _)| *g);
        let marks: Vec<core::Rect> = if live_assert {
            self.assert_marks
                .iter()
                .filter(|(g, _)| Some(*g) == generation)
                .map(|(_, r)| *r)
                .collect()
        } else {
            Vec::new()
        };
        let hover = self.assert_hover.clone().filter(|_| live_assert);
        let hover_label = hover.as_ref().map(|(_, sentence)| sentence.clone());
        let hover_rect = hover.map(|(r, sentence)| (r, sentence.is_some()));
        let transform = self.transform.clone();
        if image.is_none() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap_3()
                .child(text("Your device, in context.").text_xl())
                .child(
                    text("Choose a device and refresh to inspect.")
                        .text_sm()
                        .text_color(rgb(MUTED)),
                )
                .into_any_element();
        }
        div()
            .id("preview")
            .size_full()
            .overflow_hidden()
            .relative()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event, _, cx| view.pointer_down(event, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.pointer_up(None, cx)),
            )
            .on_mouse_move(cx.listener(|view, event, _, cx| view.pointer_move(event, cx)))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !hovered {
                    view.clear_assert_hover(cx);
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        // Mode switches can briefly leave an image without matching
                        // dimensions (e.g. Inspect before its screenshot arrives).
                        let t = image_size.and_then(|(w, h)| {
                            ViewportTransform::fit(
                                w,
                                h,
                                core::Rect {
                                    left: bounds.left().into(),
                                    top: bounds.top().into(),
                                    right: bounds.right().into(),
                                    bottom: bounds.bottom().into(),
                                },
                            )
                        });
                        transform.set(t);
                        t
                    },
                    move |_, t, window, _| {
                        if let (Some(t), Some(image)) = (t, &image) {
                            let bounds = Bounds::new(
                                point(px(t.x), px(t.y)),
                                size(px(t.width), px(t.height)),
                            );
                            let _ =
                                window.paint_image(bounds, px(0.).into(), image.clone(), 0, false);
                            if mapping && let Some(rect) = selected {
                                let r = t.view_rect(rect);
                                let b = Bounds::new(
                                    point(px(r.left), px(r.top)),
                                    size(px(r.width()), px(r.height())),
                                );
                                outline(
                                    window,
                                    b,
                                    px(0.),
                                    alpha(ACCENT, 0x22),
                                    ACCENT,
                                    BorderStyle::Solid,
                                );
                            }
                            let paint =
                                |window: &mut Window,
                                 rect: core::Rect,
                                 fill: u32,
                                 border: u32,
                                 style: BorderStyle| {
                                    let r = t.view_rect(core::Rect {
                                        left: rect.left * overlay_scale,
                                        top: rect.top * overlay_scale,
                                        right: rect.right * overlay_scale,
                                        bottom: rect.bottom * overlay_scale,
                                    });
                                    outline(
                                        window,
                                        Bounds::new(
                                            point(px(r.left), px(r.top)),
                                            size(px(r.width()), px(r.height())),
                                        ),
                                        px(3.),
                                        fill,
                                        border,
                                        style,
                                    );
                                };
                            for rect in &marks {
                                paint(
                                    window,
                                    *rect,
                                    alpha(ACCENT, 0x33),
                                    ACCENT,
                                    BorderStyle::Solid,
                                );
                            }
                            if let Some((rect, named)) = hover_rect {
                                let (fill, border) = if named {
                                    (alpha(ACCENT, 0x18), ACCENT)
                                } else {
                                    (alpha(FAIL, 0x18), RECORD)
                                };
                                paint(window, rect, fill, border, BorderStyle::Dashed);
                            }
                        }
                    },
                )
                .size_full(),
            )
            .when(live_assert, |d| {
                let (label, color) = match &hover_label {
                    Some(Some(sentence)) => (sentence.clone(), ACCENT),
                    Some(None) => (
                        "No text or accessibility label · cannot be asserted".to_string(),
                        RECORD,
                    ),
                    None => ("Hover an element to expect it visible".to_string(), MUTED),
                };
                d.child(
                    div()
                        .absolute()
                        .top_2()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(color))
                                .bg(rgb(PANEL))
                                .text_xs()
                                .text_color(rgb(color))
                                .child(label),
                        ),
                )
            })
            .into_any_element()
    }
}

/// A mark on the device screen: a dark ring under the coloured border, so it
/// shows on light and dark apps alike.
fn outline(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: Pixels,
    fill: u32,
    border: u32,
    style: BorderStyle,
) {
    window.paint_quad(quad(
        bounds,
        radius,
        rgba(0),
        px(4.),
        rgb(0x000000),
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(bounds, radius, rgba(fill), px(2.), rgb(border), style));
}
