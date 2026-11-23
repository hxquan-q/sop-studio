"""ZIP-level editable OOXML & dual-pass vector compositor package."""
from .callout_solver import (
    AnchorSpec,
    PlacedCallout,
    compute_callout_adj,
    count_leader_crossings,
    solve_four_quadrant_callouts,
)
from .compositor import composite_shaded_and_dxf
from .ooxml_injector import (
    EMU_PER_PX,
    CalloutGroup,
    count_workbook_drawing_shapes,
    inject_editable_callout_groups,
    render_template_with_xltpl_and_inject,
    verify_workbook_ooxml_integrity,
)

__all__ = [
    "AnchorSpec",
    "CalloutGroup",
    "EMU_PER_PX",
    "PlacedCallout",
    "composite_shaded_and_dxf",
    "compute_callout_adj",
    "count_leader_crossings",
    "count_workbook_drawing_shapes",
    "inject_editable_callout_groups",
    "render_template_with_xltpl_and_inject",
    "solve_four_quadrant_callouts",
    "verify_workbook_ooxml_integrity",
]
