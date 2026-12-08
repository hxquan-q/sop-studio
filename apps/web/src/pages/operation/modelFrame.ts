import { Matrix4, Raycaster, Vector2, Vector3, type Camera, type Object3D } from "three";

export type Vec3 = [number, number, number];

/** SolidCraft 导出 GLB 时是否已按 glTF 规范把 Z 朝上换成 Y 朝上。待实测。 */
export const GLB_Y_UP = true;

/** GLB 的一个长度单位合多少毫米：按 glTF 规范用米时为 1000，原样沿用毫米时为 1。待实测。 */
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

export type TreeNode = { id: number; name: string; children: TreeNode[] };

/** GLB 里带名字的节点组成的树；没有名字的节点不单列，子节点上提一级。 */
export function assemblyTree(object: Object3D): TreeNode[] {
  const children = object.children.flatMap(assemblyTree);
  const name: unknown = object.userData.name;
  return typeof name === "string" && name ? [{ id: object.id, name, children }] : children;
}
