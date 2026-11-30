"""Typed ProductGraph intermediate representation package."""
from .models import (
    ConstraintEdge,
    ConstraintKind,
    MaterialTier,
    OperationSlice,
    PartNode,
    ProductGraph,
    QtyDiscrepancy,
    RenderChannel,
    compute_slice_sha256,
)
from .persistence import ProductGraphStore
from .reconciler import (
    BomConservationError,
    reconcile_bom_step_routing,
    reconcile_zx1149_real_dataset,
)
from .topo_sorter import (
    CyclicPrecedenceError,
    build_operation_slices_kahn,
    classify_render_channel,
)

__all__ = [
    "BomConservationError",
    "ConstraintEdge",
    "ConstraintKind",
    "CyclicPrecedenceError",
    "MaterialTier",
    "OperationSlice",
    "PartNode",
    "ProductGraph",
    "ProductGraphStore",
    "QtyDiscrepancy",
    "RenderChannel",
    "build_operation_slices_kahn",
    "classify_render_channel",
    "compute_slice_sha256",
    "reconcile_bom_step_routing",
    "reconcile_zx1149_real_dataset",
]
