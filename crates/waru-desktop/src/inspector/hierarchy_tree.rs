use super::*;

impl Inspector {
    pub(super) fn hierarchy_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tree) = self.tree() else {
            return div()
                .p_4()
                .text_sm()
                .text_color(rgb(MUTED))
                .child("Hierarchy appears after capture.")
                .into_any_element();
        };
        let rows = Arc::new(tree.visible_rows(&self.expanded));
        let snapshot = self.snapshot.clone().unwrap();
        let view = cx.entity().downgrade();
        let selected = self.selected;
        let expanded = self.expanded.clone();
        let active = self.running.is_none() && !self.stale;
        uniform_list("hierarchy-rows", rows.len(), move |range, _, _| {
            let tree = &snapshot.hierarchy.as_ref().unwrap().value;
            range
                .map(|index| {
                    let id = rows[index];
                    let node = &tree.nodes[id];
                    let view = view.clone();
                    let toggle_view = view.clone();
                    let has_children = !node.children.is_empty();
                    div()
                        .id(("node", id))
                        .h(px(34.))
                        .flex()
                        .items_center()
                        .pr_2()
                        .pl(px(8. + node.depth.min(20) as f32 * 12.))
                        .gap_1()
                        .text_xs()
                        .when(selected == Some(id), |d| {
                            d.bg(rgb(0x334b37)).text_color(rgb(ACCENT))
                        })
                        .when(selected != Some(id), |d| d.hover(|d| d.bg(rgb(0x21302a))))
                        .when(!active, |d| d.opacity(0.5))
                        .child(
                            div()
                                .id(("expand", id))
                                .w(px(18.))
                                .flex_none()
                                .cursor_pointer()
                                .child(if has_children {
                                    if expanded.contains(&id) { "▾" } else { "▸" }
                                } else {
                                    "·"
                                })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    if active && has_children {
                                        let _ = toggle_view.update(cx, |v, cx| {
                                            if !v.expanded.remove(&id) {
                                                v.expanded.insert(id);
                                            }
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(node.label()),
                        )
                        .on_click(move |_, _, cx| {
                            if active {
                                let _ = view.update(cx, |v, cx| v.select(id, false, cx));
                            }
                        })
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(self.scroll.clone())
        .size_full()
        .into_any_element()
    }
}
