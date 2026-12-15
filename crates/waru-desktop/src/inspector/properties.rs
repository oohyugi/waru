use super::*;

impl Inspector {
    pub(super) fn properties_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(node) = self.selected.and_then(|id| self.tree()?.nodes.get(id)) else {
            return div().p_5().text_sm().text_color(rgb(MUTED)).child("Select an element to inspect its properties. Overlapping nodes appear as candidates below the preview.").into_any_element();
        };
        let rows = [
            "text",
            "content-desc",
            "resource-id",
            "class",
            "package",
            "bounds",
            "clickable",
            "enabled",
            "focusable",
            "focused",
            "selected",
            "checkable",
            "checked",
            "scrollable",
            "password",
        ];
        let mut panel = div()
            .id("properties-scroll")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        text(format!("NODE #{}", node.id))
                            .text_xs()
                            .text_color(rgb(ACCENT)),
                    )
                    .child(
                        button("copy-json", "Copy JSON", self.running.is_none())
                            .on_click(cx.listener(|v, _, _, cx| v.copy_json(cx))),
                    ),
            );
        for key in rows {
            let value = node.attributes.get(key).cloned();
            let copy = value.clone();
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(text(key).text_xs().text_color(rgb(MUTED)))
                            .child(
                                div()
                                    .id(SharedString::from(format!("copy-{key}")))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(ACCENT))
                                    .child("Copy")
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        if v.running.is_none()
                                            && let Some(value) = &copy
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                value.clone(),
                                            ));
                                            v.copy_status = format!("{key} copied");
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        text(
                            value
                                .filter(|v| !v.is_empty())
                                .unwrap_or_else(|| "—".into()),
                        )
                        .text_sm()
                        .whitespace_normal()
                        .w_full()
                        .overflow_hidden(),
                    ),
            );
        }
        let extras: Vec<_> = node
            .attributes
            .iter()
            .filter(|(k, _)| !rows.contains(&k.as_str()))
            .collect();
        if !extras.is_empty() {
            panel = panel.child(text("OTHER ATTRIBUTES").text_xs().text_color(rgb(MUTED)));
        }
        for (k, v) in extras {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(text(k.clone()).text_xs().text_color(rgb(MUTED)))
                    .child(
                        text(v.clone())
                            .text_sm()
                            .whitespace_normal()
                            .w_full()
                            .overflow_hidden(),
                    ),
            );
        }
        panel.into_any_element()
    }
}
