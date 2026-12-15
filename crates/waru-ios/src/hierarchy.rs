use serde_json::Value;
use std::collections::BTreeMap;
use waru_core::{Hierarchy, InspectError, Rect, Result, UiNode};

pub fn parse_hierarchy(bytes: &[u8], scale: f32) -> Result<Hierarchy> {
    if !scale.is_finite() || scale <= 0. {
        return Err(InspectError::new("geometry", "Invalid display scale"));
    }
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| InspectError::new("hierarchy", e.to_string()))?;
    let roots = value
        .as_array()
        .ok_or_else(|| InspectError::new("hierarchy", "Expected idb accessibility node array"))?;
    let mut tree = Hierarchy {
        nodes: vec![],
        roots: vec![],
        rotation: Some(0),
    };
    for root in roots {
        let id = append(root, None, 0, scale, &mut tree)?;
        tree.roots.push(id);
    }
    Ok(tree)
}
fn append(
    v: &Value,
    parent: Option<usize>,
    depth: usize,
    scale: f32,
    tree: &mut Hierarchy,
) -> Result<usize> {
    if depth > 128 || tree.nodes.len() >= 20000 {
        return Err(InspectError::new(
            "hierarchy",
            "iOS accessibility tree exceeds safety limit",
        ));
    }
    let object = v
        .as_object()
        .ok_or_else(|| InspectError::new("hierarchy", "Invalid accessibility node"))?;
    let mut attributes: BTreeMap<String, String> = object
        .iter()
        .filter(|(k, _)| k.as_str() != "children")
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .collect();
    let role = v["role"].as_str().or(v["type"].as_str()).unwrap_or("");
    let password = role.to_lowercase().contains("secure")
        || v["type"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("secure");
    attributes.insert("class".into(), role.into());
    attributes.insert(
        "content-desc".into(),
        v["AXLabel"].as_str().unwrap_or("").trim().into(),
    );
    let label = v["AXLabel"].as_str().unwrap_or("").trim();
    let value = v["AXValue"].as_str().unwrap_or("");
    let input = role.contains("TextField") || role.contains("TextView");
    let text = if password {
        ""
    } else if (input && !value.is_empty()) || label.is_empty() {
        value
    } else {
        label
    };
    attributes.insert("text".into(), text.into());
    attributes.insert(
        "resource-id".into(),
        v["AXUniqueId"].as_str().unwrap_or("").into(),
    );
    attributes.insert("password".into(), password.to_string());
    if password {
        attributes.remove("AXValue");
    }
    let scrollable = v["traits"]
        .as_array()
        .is_some_and(|a| a.iter().any(|t| t.as_str() == Some("Scrollable")))
        || role.contains("Scroll")
        || role.contains("Table");
    attributes.insert("scrollable".into(), scrollable.to_string());
    let f = &v["frame"];
    let bounds = (|| {
        let x = f["x"].as_f64()? as f32;
        let y = f["y"].as_f64()? as f32;
        let w = f["width"].as_f64()? as f32;
        let h = f["height"].as_f64()? as f32;
        let b = Rect {
            left: x * scale,
            top: y * scale,
            right: (x + w) * scale,
            bottom: (y + h) * scale,
        };
        b.valid().then_some(b)
    })();
    let id = tree.nodes.len();
    tree.nodes.push(UiNode {
        id,
        parent,
        depth,
        children: vec![],
        bounds,
        attributes,
    });
    for child in v["children"].as_array().into_iter().flatten() {
        let child = append(child, Some(id), depth + 1, scale, tree)?;
        tree.nodes[id].children.push(child);
    }
    Ok(id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retina_bounds_nested_nodes_and_password() {
        let t=parse_hierarchy(br#"[{"role":"AXApplication","frame":{"x":0,"y":0,"width":428,"height":926},"children":[{"role":"AXButton","AXLabel":"Settings","AXUniqueId":"settings","frame":{"x":10,"y":20,"width":30,"height":40}},{"role":"AXSecureTextField","AXValue":"secret","frame":{"x":0,"y":0,"width":1,"height":1}}]}]"#,3.).unwrap();
        assert_eq!(
            t.nodes[1].bounds.unwrap(),
            Rect {
                left: 30.,
                top: 60.,
                right: 120.,
                bottom: 180.
            }
        );
        assert_eq!(t.nodes[1].parent, Some(0));
        assert_eq!(t.nodes[0].children, vec![1, 2]);
        assert_eq!(t.nodes[1].label(), "Settings");
        assert_eq!(t.nodes[2].attr("text"), "");
        assert_eq!(t.nodes[2].attr("AXValue"), "");
    }
}
