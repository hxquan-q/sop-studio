use super::*;

pub(super) fn locate(
    store: &Store,
    ctx: &Ctx,
    shaft: &str,
    host: &str,
) -> sop_store::Result<Value> {
    let pid = ctx.project()?;
    let project = store.project(pid)?;
    let views: BTreeMap<_, _> = project.views.iter().map(|v| (&v.id, &v.source)).collect();
    let mut items = Vec::new();
    let mut total = 0;
    let mut used = 0;
    for page in store.pages(pid)? {
        if !assembly_materials::may_read(&ctx.role, &page.operation_id) {
            continue;
        }
        let mut materials = Vec::new();
        let mut panels = Vec::new();
        for (target, path) in [("shaft", shaft), ("host", host)] {
            for line in &page.materials {
                if assembly_materials::registered_paths(line)
                    .iter()
                    .any(|p| p == path)
                {
                    materials.push(json!({"target":target,"materialSeq":line.seq}));
                }
            }
            for panel in &page.panels {
                let Some(ViewSource::Cad { recipe }) = views.get(&panel.view_id) else {
                    continue;
                };
                for selector in &recipe.selectors {
                    if selector.role != SelectorRole::Hidden && selector.occurrence_path == path {
                        panels
                            .push(json!({"target":target,"panelId":panel.id,"role":selector.role}));
                    }
                }
            }
        }
        if materials.is_empty() && panels.is_empty() {
            continue;
        }
        total += 1;
        let item = json!({"pageId":page.id,"operationId":page.operation_id,
            "materials":materials,"panels":panels});
        used += item.to_string().len() + 1;
        if used <= 4000 {
            items.push(item);
        }
    }
    Ok(json!({"total":total,"items":items,"truncated":total > items.len()}))
}
