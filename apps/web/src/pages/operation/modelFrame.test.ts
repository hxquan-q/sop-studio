import { Box3, BoxGeometry, CylinderGeometry, Group, Mesh, PerspectiveCamera, Ray, Raycaster, Vector3, type Object3D } from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { describe, expect, it } from "vitest";
import { assemblyTree, findByBounds, glbToSolidCraft, solidCraftRay, toNdc, toSolidCraft, viewDirection, type Vec3 } from "./modelFrame";

/** 按 glTF 2.0 二进制格式拼一个 GLB：头、JSON 块、BIN 块，各块按 4 字节对齐。 */
function glb(json: object, bin: Uint8Array): ArrayBuffer {
  const text = new TextEncoder().encode(JSON.stringify(json));
  const jsonLength = Math.ceil(text.length / 4) * 4;
  const binLength = Math.ceil(bin.length / 4) * 4;
  const total = 12 + 8 + jsonLength + 8 + binLength;
  const buffer = new ArrayBuffer(total);
  const view = new DataView(buffer);
  const bytes = new Uint8Array(buffer);
  view.setUint32(0, 0x46546c67, true);
  view.setUint32(4, 2, true);
  view.setUint32(8, total, true);
  view.setUint32(12, jsonLength, true);
  view.setUint32(16, 0x4e4f534a, true);
  bytes.set(text, 20);
  bytes.fill(0x20, 20 + text.length, 20 + jsonLength);
  const binStart = 20 + jsonLength;
  view.setUint32(binStart, binLength, true);
  view.setUint32(binStart + 4, 0x004e4942, true);
  bytes.set(bin, binStart + 8);
  return buffer;
}

/** 一个三角形，单位按 glTF 规范为米：一处挂在具名节点下并上移 1 cm，一处挂在无名节点下。 */
function sample() {
  const positions = new Float32Array([0, 0, 0, 0.1, 0, 0, 0, 0.1, 0]);
  return glb({
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [
      { name: "总装:1", children: [1, 2] },
      { name: "壳体:1", mesh: 0, translation: [0, 0, 0.01] },
      { mesh: 0, translation: [0.5, 0, 0] },
    ],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: "VEC3", min: [0, 0, 0], max: [0.1, 0.1, 0] }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: positions.byteLength }],
    buffers: [{ byteLength: positions.byteLength }],
  }, new Uint8Array(positions.buffer));
}

/** 照 SolidCraft glb.rs 的结构：顶点用毫米、Z 朝上，根节点绕 X 轴转 −90° 并缩放 0.001。 */
function solidCraftLike() {
  const positions = new Float32Array([10, 20, 30, 110, 20, 30, 10, 20, 130]);
  return glb({
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [
      { rotation: [-Math.SQRT1_2, 0, 0, Math.SQRT1_2], scale: [0.001, 0.001, 0.001], children: [1] },
      { name: "壳体:1", mesh: 0 },
    ],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: "VEC3", min: [10, 20, 30], max: [110, 20, 130] }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: positions.byteLength }],
    buffers: [{ byteLength: positions.byteLength }],
  }, new Uint8Array(positions.buffer));
}

async function mounted(buffer = sample()) {
  const gltf = await new GLTFLoader().parseAsync(buffer, "");
  const root = new Group();
  root.applyMatrix4(glbToSolidCraft());
  root.add(gltf.scene);
  root.updateMatrixWorld(true);
  let named: Object3D | undefined;
  gltf.scene.traverse((object) => {
    if (object.userData.name === "壳体:1") named = object;
  });
  return { gltf, root, named };
}

function expectClose(actual: Vec3, expected: Vec3) {
  actual.forEach((value, index) => expect(value).toBeCloseTo(expected[index]!, 6));
}

describe("GLB 到 SolidCraft 坐标", () => {
  it("默认按 glTF 规范：Y 朝上换回 Z 朝上，米换成毫米", () => {
    expectClose(toSolidCraft([1, 2, 3]), [1000, -3000, 2000]);
    expectClose(toSolidCraft([0, 1, 0]), [0, 0, 1000]);
  });

  it("两项假设都可单独关掉", () => {
    expectClose(toSolidCraft([1, 2, 3], glbToSolidCraft(false, 1)), [1, 2, 3]);
    expectClose(toSolidCraft([1, 2, 3], glbToSolidCraft(true, 1)), [1, -3, 2]);
    expectClose(toSolidCraft([1, 2, 3], glbToSolidCraft(false, 1000)), [1000, 2000, 3000]);
  });

  it("合成 GLB 挂到根节点后，世界坐标就是 SolidCraft 坐标", async () => {
    const { named } = await mounted();
    expect(named).toBeDefined();
    const box = new Box3().setFromObject(named!);
    expectClose(box.min.toArray() as Vec3, [0, -10, 0]);
    expectClose(box.max.toArray() as Vec3, [100, -10, 100]);
  });

  it("按 SolidCraft 导出结构加载后，换回的就是原来的毫米 Z 朝上坐标", async () => {
    const { named } = await mounted(solidCraftLike());
    const box = new Box3().setFromObject(named!);
    expectClose(box.min.toArray() as Vec3, [10, 20, 30]);
    expectClose(box.max.toArray() as Vec3, [110, 20, 130]);
  });
});

describe("视线", () => {
  it("过画布上任一点的视线穿过该点对应的 SolidCraft 坐标", () => {
    const camera = new PerspectiveCamera(35, 1.5, 0.1, 1e5);
    camera.up.set(0, 0, 1);
    camera.position.set(300, -400, 250);
    camera.lookAt(0, 0, 0);
    camera.updateMatrixWorld();
    const target = new Vector3(...toSolidCraft([0.05, 0.02, 0.03]));
    const ndc = target.clone().project(camera);
    const { origin, direction } = solidCraftRay(camera, ndc);
    expectClose(origin, [300, -400, 250]);
    expect(new Vector3(...direction).length()).toBeCloseTo(1, 9);
    expect(new Ray(new Vector3(...origin), new Vector3(...direction)).distanceToPoint(target)).toBeLessThan(1e-6);
  });

  it("沿视线打到合成 GLB 上的命中点用 SolidCraft 毫米坐标", async () => {
    const { root } = await mounted();
    const camera = new PerspectiveCamera(35, 1, 1, 1e5);
    camera.up.set(0, 0, 1);
    camera.position.set(30, -500, 30);
    camera.lookAt(30, 0, 30);
    camera.updateMatrixWorld();
    const { origin, direction } = solidCraftRay(camera, { x: 0, y: 0 });
    expectClose(direction, [0, 1, 0]);
    const hit = new Raycaster(new Vector3(...origin), new Vector3(...direction))
      .intersectObject(root, true)
      .find((item) => item.object instanceof Mesh);
    expect(hit?.object.userData.name).toBe("壳体:1");
    expectClose(hit!.point.toArray() as Vec3, [30, -10, 30]);
  });

  it("画布像素换成标准化设备坐标", () => {
    const rect = { left: 10, top: 20, width: 200, height: 100 };
    expect(toNdc(110, 70, rect)).toEqual({ x: 0, y: 0 });
    expect(toNdc(10, 20, rect)).toEqual({ x: -1, y: 1 });
    expect(toNdc(210, 120, rect)).toEqual({ x: 1, y: -1 });
  });
});

describe("观察方向", () => {
  /** SolidCraft 环绕相机的视线方向，与 sop-render `Orbit::forward` 同一公式。 */
  const forward = (yaw: number, pitch: number): Vec3 => [
    Math.sin(yaw) * Math.cos(pitch),
    Math.cos(yaw) * Math.cos(pitch),
    -Math.sin(pitch),
  ];

  it("预览相机的方向就是 SolidCraft 环绕相机的视线方向", () => {
    const target = new Vector3(25.8, 144.4, 9.35);
    for (const [yaw, pitch] of [[0.6, 0.55], [0.52, 0.78], [-2.1, -0.3], [3.0, 1.2]] as const) {
      const look = forward(yaw, pitch);
      const camera = new PerspectiveCamera();
      camera.up.set(0, 0, 1);
      camera.position.copy(target).addScaledVector(new Vector3(...look), -300);
      camera.lookAt(target);
      expectClose(viewDirection(camera), look);
    }
  });

  it("SolidCraft 的 Z 朝上对应 glTF 的 Y 朝上，+Y 对应 glTF 的 −Z", () => {
    const toGlb = glbToSolidCraft().invert();
    expectClose(new Vector3(0, 0, 1).transformDirection(toGlb).toArray() as Vec3, [0, 1, 0]);
    expectClose(new Vector3(0, 1, 0).transformDirection(toGlb).toArray() as Vec3, [0, 0, -1]);
  });
});

describe("装配树", () => {
  it("只列带名字的节点，用 GLB 里的原名", async () => {
    const { gltf } = await mounted();
    const tree = assemblyTree(gltf.scene);
    expect(tree.map((node) => node.name)).toEqual(["总装:1"]);
    expect(tree[0]!.children.map((node) => node.name)).toEqual(["壳体:1"]);
    expect(tree[0]!.children[0]!.children).toEqual([]);
  });
});

describe("按包围盒认实例", () => {
  const bounds = (min: Vec3, max: Vec3) => new Box3(new Vector3(...min), new Vector3(...max));

  /** 两根斜放的圆柱（轴线在 XY 平面内，与 Y 成 45°），一组由两块方块拼成的子装配。 */
  function scene() {
    const root = new Group();
    const rod = new CylinderGeometry(5, 5, 100, 12);
    const [first, second] = ([0, 60] as const).map((x) => {
      const mesh = new Mesh(rod);
      mesh.rotation.z = Math.PI / 4;
      mesh.position.set(x, 0, 0);
      root.add(mesh);
      return mesh;
    });
    const group = new Group();
    for (const x of [-10, 10]) {
      const block = new Mesh(new BoxGeometry(20, 20, 20));
      block.position.x = x;
      group.add(block);
    }
    group.position.set(0, 500, 0);
    root.add(group);
    root.updateMatrixWorld(true);
    return { root, first, second, group };
  }

  it("斜放的圆柱按精确盒认出，离散网格略小于精确几何也算", () => {
    const { root, first, second } = scene();
    // 半径 5、长 100 的圆柱斜 45°，精确半宽 (50 + 5)/√2。
    const half = 55 / Math.SQRT2;
    expect(findByBounds(root, bounds([-half, -half, -5], [half, half, 5]))).toBe(first);
    expect(findByBounds(root, bounds([60 - half, -half, -5], [60 + half, half, 5]))).toBe(second);
  });

  it("目标是子装配时认出组节点", () => {
    const { root, group } = scene();
    expect(findByBounds(root, bounds([-20, 490, -10], [20, 510, 10]))).toBe(group);
  });

  it("没有吻合的节点时不猜", () => {
    const { root } = scene();
    expect(findByBounds(root, bounds([-20, 480, -10], [20, 510, 10]))).toBeUndefined();
    expect(findByBounds(root, bounds([1000, 1000, 1000], [1010, 1010, 1010]))).toBeUndefined();
  });
});
