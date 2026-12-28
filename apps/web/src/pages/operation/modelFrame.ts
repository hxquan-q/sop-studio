import { Box3, Matrix4, Mesh, Raycaster, Vector2, Vector3, type Camera, type Object3D } from "three";

export type Vec3 = [number, number, number];

/*
 * 源码已核：SolidCraft crates/io/src/glb.rs（应用固定的两版逐字相同）。顶点和实例节点矩阵都用毫米、
 * Z 轴朝上；根节点加 rotation [-√½, 0, 0, √½]（绕 X 轴 −90°）和 scale [0.001, 0.001, 0.001]
 * （glb.rs:730-734）。按根节点加载后场景是米、Y 轴朝上，(x, y, z) 映射为 0.001·(x, z, −y)。
 */

/** 导出的 GLB 已换成 Y 轴朝上。源码已核，出处见上。 */
export const GLB_Y_UP = true;

/** GLB 的一个长度单位合 1000 毫米（根节点 scale 0.001）。源码已核，出处见上。 */
export const GLB_UNIT_MM = 1000;

/**
 * GLB 场景坐标到 SolidCraft 模型坐标（毫米，Z 轴朝上）的变换。挂在模型根节点上，
 * 之后场景的世界坐标就是 SolidCraft 坐标，相机算出的视线可以直接交给 `view.pick`。
 */
export function glbToSolidCraft(yUp = GLB_Y_UP, unitMm = GLB_UNIT_MM): Matrix4 {
  const matrix = new Matrix4().makeScale(unitMm, unitMm, unitMm);
  // glTF 的 (x, y, z) 对应 SolidCraft 的 (x, −z, y)，即绕 X 轴转 +90°。
  if (yUp) matrix.premultiply(new Matrix4().makeRotationX(Math.PI / 2));
  return matrix;
}

export function toSolidCraft(point: Vec3, matrix = glbToSolidCraft()): Vec3 {
  return new Vector3(...point).applyMatrix4(matrix).toArray() as Vec3;
}

/** 画布上一点换成标准化设备坐标：x、y 在 −1…1，y 向上。 */
export function toNdc(clientX: number, clientY: number, rect: { left: number; top: number; width: number; height: number }) {
  return {
    x: ((clientX - rect.left) / rect.width) * 2 - 1,
    y: -((clientY - rect.top) / rect.height) * 2 + 1,
  };
}

/** 过画布上一点的视线，用场景世界坐标，也就是 SolidCraft 坐标。方向为单位向量。 */
export function solidCraftRay(camera: Camera, ndc: { x: number; y: number }): { origin: Vec3; direction: Vec3 } {
  const raycaster = new Raycaster();
  raycaster.setFromCamera(new Vector2(ndc.x, ndc.y), camera);
  return {
    origin: raycaster.ray.origin.toArray() as Vec3,
    direction: raycaster.ray.direction.toArray() as Vec3,
  };
}

/** 相机从自身指向目标的单位方向，用场景世界坐标，也就是 SolidCraft 坐标，可直接作为出图的观察方向。 */
export function viewDirection(camera: Camera): Vec3 {
  return camera.getWorldDirection(new Vector3()).toArray() as Vec3;
}

export type TreeNode = { id: number; name: string; children: TreeNode[] };

/**
 * GLB 里带名字的节点组成的树；没有名字的节点不单列，子节点上提一级。
 * 节点名就是实例名 `{组件名}:{k}`，整机内唯一，但节点不带实例 ID；要换回 ID 得拿名字路径去对
 * `component.list`，本版只显示不换算。
 */
export function assemblyTree(object: Object3D): TreeNode[] {
  const children = object.children.flatMap(assemblyTree);
  const name: unknown = object.userData.name;
  return typeof name === "string" && name ? [{ id: object.id, name, children }] : children;
}

/** 后端的包围盒按精确几何算，显示网格是离散的，两者的偏差在对角线的这个比例以内才算同一个实例。 */
const BOUNDS_TOLERANCE = 0.02;

/** 逐顶点算出的世界包围盒；粗盒已在累计范围内的网格不会再撑大它，跳过。 */
function preciseBox(node: Object3D): Box3 {
  const box = new Box3();
  const part = new Box3();
  node.traverse((object) => {
    if (object instanceof Mesh && !box.containsBox(part.setFromObject(object))) box.union(part.setFromObject(object, true));
  });
  return box;
}

/** 世界包围盒与 `bounds` 最吻合的节点，可能是子装配；都不够吻合时为 `undefined`。 */
export function findByBounds(root: Object3D, bounds: Box3): Object3D | undefined {
  let least = bounds.getSize(new Vector3()).length() * BOUNDS_TOLERANCE;
  const inner = bounds.clone().expandByScalar(-least);
  const rough = new Box3();
  let found: Object3D | undefined;
  root.traverse((node) => {
    // 粗盒总比精确盒大，套不住的不必逐顶点算。
    if (!rough.setFromObject(node).containsBox(inner)) return;
    const box = preciseBox(node);
    const off = Math.max(...box.min.sub(bounds.min).toArray().map(Math.abs), ...box.max.sub(bounds.max).toArray().map(Math.abs));
    if (off >= least) return;
    least = off;
    found = node;
  });
  return found;
}
