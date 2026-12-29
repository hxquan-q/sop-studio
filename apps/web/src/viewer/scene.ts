import { Matrix3, Mesh, Vector3, type Object3D } from "three";

/** 一个实体：完整实例 ID（如 `2/4`）和它的全部网格，多图元实体有多个网格。 */
export type Body = { path: string; meshes: Mesh[] };

/** GLB 的 `extras.path_ids` 是一条实例路径的各段，如 `["2", "4"]`。 */
function instancePath(node: Object3D): string | undefined {
  const ids: unknown = node.userData.path_ids;
  return Array.isArray(ids) && ids.length > 0 && ids.every((id) => typeof id === "string" && id) ? ids.join("/") : undefined;
}

/** 网格归属最近的带标识节点；有网格找不到归属就抛错。 */
export function collectBodies(root: Object3D): Body[] {
  const bodies: Body[] = [];
  const visit = (node: Object3D, owner?: Body) => {
    const path = instancePath(node);
    const body = path ? { path, meshes: [] } : owner;
    if (path && body) bodies.push(body);
    if (node instanceof Mesh) {
      if (!body) throw new Error(`模型网格缺少实例标识：${node.name || "未命名"}`);
      body.meshes.push(node);
    }
    for (const child of node.children) visit(child, body);
  };
  visit(root);
  if (!bodies.some((body) => body.meshes.length)) throw new Error("模型里没有实体");
  return bodies;
}

/** 选中路径及其后代的实体，按路径分段匹配；空选择为整机，有路径未命中就抛错。 */
export function selectBodies(bodies: readonly Body[], paths: readonly string[]): Body[] {
  if (!paths.length) return [...bodies];
  const within = (body: Body, path: string) => body.path === path || body.path.startsWith(`${path}/`);
  const missing = paths.filter((path) => !bodies.some((body) => body.meshes.length && within(body, path)));
  if (missing.length) throw new Error(`模型中找不到实例：${missing.join("、")}`);
  return bodies.filter((body) => paths.some((path) => within(body, path)));
}

/** 全部顶点沿 `direction` 的最大投影。按包围盒上界从大到小查，上界不超过已得结果时即可停。 */
function support(meshes: readonly Mesh[], direction: Vector3): number {
  const ranked = meshes.map((mesh) => {
    const { geometry, matrixWorld } = mesh;
    if (!geometry.boundingBox) geometry.computeBoundingBox();
    const { min, max } = geometry.boundingBox!;
    const axis = direction.clone().applyMatrix3(new Matrix3().setFromMatrix4(matrixWorld).transpose());
    const offset = direction.dot(new Vector3().setFromMatrixPosition(matrixWorld));
    const bound = offset + Math.max(axis.x * min.x, axis.x * max.x)
      + Math.max(axis.y * min.y, axis.y * max.y) + Math.max(axis.z * min.z, axis.z * max.z);
    return { position: geometry.getAttribute("position"), axis, offset, bound };
  }).sort((left, right) => right.bound - left.bound);
  let most = -Infinity;
  for (const { position, axis, offset, bound } of ranked) {
    if (bound <= most) break;
    for (let index = 0; index < position.count; index += 1) {
      most = Math.max(most, offset + axis.x * position.getX(index) + axis.y * position.getY(index) + axis.z * position.getZ(index));
    }
  }
  return most;
}

const CENTERING_STEPS = 8;

/**
 * 沿 `back`（目标指向相机的单位向量）看时，让网格的透视投影居中、并刚好填满画面的机位。
 * `tanX`、`tanY` 是留白后的半视角正切。
 */
export function frameMeshes(meshes: readonly Mesh[], back: Vector3, worldUp: Vector3, tanX: number, tanY: number) {
  const right = worldUp.clone().cross(back).normalize();
  const up = back.clone().cross(right);
  const middle = (support(meshes, back) - support(meshes, back.clone().negate())) / 2;
  // 斜率为 ±tangent 的两个平面夹住全部顶点时，交线的横向位置和沿 back 的位置。
  const wedge = (axis: Vector3, tangent: number) => {
    const lean = back.clone().multiplyScalar(tangent);
    const upper = support(meshes, lean.clone().add(axis));
    const lower = support(meshes, lean.clone().sub(axis));
    return { center: (upper - lower) / 2, depth: (upper + lower) / (2 * tangent) };
  };
  const horizontal = wedge(right, tanX);
  const vertical = wedge(up, tanY);
  const depth = Math.max(horizontal.depth, vertical.depth);
  // 没顶满的那一轴收窄夹角，直到交线落在相机处，这时投影两侧留白相等。
  const center = (axis: Vector3, tangent: number, fitted: { center: number; depth: number }) => {
    let current = fitted;
    let slope = tangent;
    for (let step = 0; step < CENTERING_STEPS && current.depth < depth; step += 1) {
      slope *= (current.depth - middle) / (depth - middle);
      current = wedge(axis, slope);
    }
    return current.center;
  };
  const target = right.multiplyScalar(center(right.clone(), tanX, horizontal))
    .add(up.multiplyScalar(center(up.clone(), tanY, vertical)))
    .addScaledVector(back, middle);
  return { target, position: target.clone().addScaledVector(back, depth - middle) };
}
