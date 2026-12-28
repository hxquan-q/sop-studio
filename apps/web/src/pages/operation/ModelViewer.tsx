import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { useEffect, useRef, useState } from "react";
import {
  Box3,
  Box3Helper,
  Color,
  DirectionalLight,
  Group,
  HemisphereLight,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  NotEqualStencilFunc,
  Object3D,
  PerspectiveCamera,
  Raycaster,
  ReplaceStencilOp,
  Scene,
  SphereGeometry,
  Vector2,
  Vector3,
  WebGLRenderer,
  WebGLRenderTarget,
  type Material,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { ApiError, errorText, projectFileUrl } from "../../lib/api";
import { pickInstance } from "../../lib/viewer";
import type { PickHit } from "../../model/PickHit";
import { assemblyTree, findByBounds, glbToSolidCraft, solidCraftRay, toNdc, viewDirection, type TreeNode, type Vec3 } from "./modelFrame";
import { useViewerStatus } from "./useViewerStatus";
import "./viewer.css";

/** 和出图默认视角一致。 */
const YAW = 0.6;
const PITCH = 0.55;
/** 定位实例时试的机位，第一个是默认；机器可能只从下方敞开，所以上下都试。 */
const VIEWS: View[] = [
  ...[PITCH, -PITCH].flatMap((pitch) => [0, 1, 2, 3].map((quarter): View => [YAW + quarter * Math.PI / 2, pitch])),
  [YAW, 1.3], [YAW, -1.3],
];
/** 默认机位看到的不少于最佳机位的这个比例，就不换。 */
const KEEP_DEFAULT = 0.7;
/** 机位评估的离屏边长，像素。 */
const PROBE = 96;
/** 最佳机位也只看到画面的这个比例以下，算埋在里面。 */
const BURIED = 0.005;
/** 定位实例时，实例的对角线占画面较窄一边的比例。 */
const TARGET_SHARE = 0.4;
/** 按下到抬起移动不超过这么多像素算点击，否则是转动视角。 */
const CLICK_SLOP = 4;
const HOVER = new MeshStandardMaterial({ color: 0x4c8dff, emissive: 0x1d3f8f });

type Ray = { origin: Vec3; direction: Vec3 };
export type SceneBounds = { min: Vec3; max: Vec3 };
type View = readonly [yaw: number, pitch: number];
/** 正在强调的实例：换过材质的网格及其原材质，和共用几何的透出层。 */
type Focus = { bounds: SceneBounds; view: View; swapped: { mesh: Mesh; material: Material | Material[] }[]; through: Mesh[] };
type OnView = (read: (() => Vec3) | undefined) => void;
type SceneOptions = {
  mode: "pick"; onPick: (ray: Ray) => void; point?: Vec3;
} | {
  mode: "inspect"; bounds?: SceneBounds;
};

/** 从观察目标指向相机的单位向量。 */
function toEye([yaw, pitch]: View) {
  return new Vector3(-Math.sin(yaw) * Math.cos(pitch), -Math.cos(yaw) * Math.cos(pitch), Math.sin(pitch));
}

/** 载入 GLB；选件位置预览复用场景，但不启用任何拾取或选择处理。 */
function useModelScene(url: string | undefined, options: SceneOptions, onView?: OnView) {
  const host = useRef<HTMLDivElement>(null);
  const [tree, setTree] = useState<TreeNode[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const currentOptions = useRef(options);
  currentOptions.current = options;
  const { mode } = options;
  const point = mode === "pick" ? options.point : undefined;
  const bounds = mode === "inspect" ? options.bounds : undefined;
  const scene = useRef<{ marker: Mesh; locate: (bounds?: SceneBounds) => void; render: () => void }>(undefined);

  useEffect(() => {
    const element = host.current;
    if (!element || !url) return;
    let renderer: WebGLRenderer;
    try {
      renderer = new WebGLRenderer({ antialias: true, stencil: true });
    } catch (failure) {
      setError(errorText(failure));
      return;
    }
    setError("");
    setLoading(true);
    renderer.setPixelRatio(window.devicePixelRatio);
    element.appendChild(renderer.domElement);

    const world = new Scene();
    world.background = new Color(0xf4f5f7);
    const camera = new PerspectiveCamera(35, 1, 1, 1e7);
    camera.up.set(0, 0, 1);
    const sky = new HemisphereLight(0xffffff, 0x8a8f99, 2);
    sky.position.set(0, 0, 1);
    const headlight = new DirectionalLight(0xffffff, 1.5);
    headlight.position.set(0.4, 0.6, 0);
    headlight.target.position.set(0, 0, -1);
    camera.add(headlight, headlight.target);
    world.add(sky, camera);

    const root = new Group();
    root.applyMatrix4(glbToSolidCraft());
    world.add(root);
    const pin = new Mesh(new SphereGeometry(1, 16, 12), new MeshBasicMaterial({ color: 0xe8590c, depthTest: false }));
    pin.renderOrder = 1;
    pin.visible = false;
    world.add(pin);
    const outline = new Box3Helper(new Box3(), new Color(0x2458ac));
    for (const material of [outline.material].flat()) material.depthTest = false;
    outline.renderOrder = 2;
    outline.visible = false;
    world.add(outline);

    // 实体最后画并在模板里记下看得见的像素，透出层只补其余像素，自己的背面不会叠到正面上。
    const accent = { color: 0xff1f8f, emissive: 0x7a0040, stencilWrite: true, stencilRef: 1 };
    const solid = new MeshStandardMaterial({ ...accent, stencilZPass: ReplaceStencilOp });
    const ghost = new MeshStandardMaterial({
      ...accent, stencilFunc: NotEqualStencilFunc, transparent: true, opacity: 0.5, depthTest: false, depthWrite: false,
    });
    const glass = new MeshStandardMaterial({ color: 0x8a8f99, transparent: true, opacity: 0.12, depthWrite: false });

    const controls = new OrbitControls(camera, renderer.domElement);
    let assembly: Box3 | undefined;
    let focus: Focus | undefined;
    let nearest = camera.near;
    // 近裁面：认出实例时只留够深度精度；没认出时贴着外框裁掉前面的外壳；看整机时贴着整机。
    const clipFront = () => {
      const box = outline.visible ? outline.box : assembly;
      if (mode !== "inspect" || !box) return;
      const front = focus ? camera.position.distanceTo(controls.target) * 0.02
        : camera.position.distanceTo(box.getCenter(new Vector3())) - box.getSize(new Vector3()).length() * 0.55;
      camera.near = Math.max(nearest, front);
      camera.updateProjectionMatrix();
    };
    let frame = 0;
    const render = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        clipFront();
        renderer.render(world, camera);
      });
    };
    controls.addEventListener("change", render);
    /** 相机到目标的距离：整机铺满画面；认出的实例留出周围结构，但不比看整机更远。 */
    const distanceTo = (box: Box3, close: boolean) => {
      const size = box.getSize(new Vector3()).length() || 1;
      if (mode !== "inspect") return size * 1.4;
      const halfFov = Math.atan(Math.tan(Math.PI * camera.fov / 360) * Math.min(1, camera.aspect));
      // 框住包围盒外接球，取画面较窄轴的视角并留出边距。
      const fit = size * 0.55 / Math.sin(halfFov);
      if (!close || !assembly) return fit;
      const whole = assembly.getSize(new Vector3()).length() * 0.55 / Math.sin(halfFov);
      return Math.max(fit, Math.min(whole, size / (2 * Math.tan(halfFov) * TARGET_SHARE)));
    };
    /** 各机位离屏画一遍，按目标没被挡住的像素选；先全黑写深度，再只把目标画白。 */
    const chooseView = (box: Box3, whole: Box3, meshes: Mesh[]) => {
      const center = box.getCenter(new Vector3());
      const radius = box.getSize(new Vector3()).length() / 2;
      // 从整机外面看，免得相机落在外壳里面、漏算它的遮挡。
      const distance = whole.getSize(new Vector3()).length() + radius;
      const probe = new PerspectiveCamera(2 * Math.asin(radius / distance) * 180 / Math.PI, 1, distance * 0.02, distance + radius);
      probe.up.copy(camera.up);
      const target = new WebGLRenderTarget(PROBE, PROBE);
      const black = new MeshBasicMaterial({ color: 0x000000 });
      const white = new MeshBasicMaterial({ color: 0xffffff });
      const pixels = new Uint8Array(PROBE * PROBE * 4);
      const { background } = world;
      world.background = null;
      for (const mesh of meshes) mesh.layers.enable(1);
      renderer.setRenderTarget(target);
      const seen = VIEWS.map((view) => {
        probe.position.copy(center).addScaledVector(toEye(view), distance);
        probe.lookAt(center);
        renderer.autoClear = true;
        world.overrideMaterial = black;
        probe.layers.set(0);
        renderer.render(world, probe);
        renderer.autoClear = false;
        world.overrideMaterial = white;
        probe.layers.set(1);
        renderer.render(world, probe);
        renderer.readRenderTargetPixels(target, 0, 0, PROBE, PROBE, pixels);
        return pixels.reduce((count, value, index) => count + (index % 4 === 0 && value > 127 ? 1 : 0), 0);
      });
      renderer.setRenderTarget(null);
      renderer.autoClear = true;
      world.overrideMaterial = null;
      world.background = background;
      for (const mesh of meshes) mesh.layers.disable(1);
      for (const item of [target, black, white]) item.dispose();
      const most = Math.max(...seen);
      return {
        view: VIEWS[seen[0]! >= most * KEEP_DEFAULT ? 0 : seen.indexOf(most)]!,
        buried: most < PROBE * PROBE * BURIED,
      };
    };
    const release = () => {
      for (const { mesh, material } of focus?.swapped ?? []) {
        mesh.material = material;
        mesh.renderOrder = 0;
      }
      for (const mesh of focus?.through ?? []) mesh.removeFromParent();
      focus = undefined;
    };
    const highlight = (bounds: SceneBounds, box: Box3, whole: Box3) => {
      const meshes: Mesh[] = [];
      findByBounds(root, box)?.traverse((object) => { if (object instanceof Mesh) meshes.push(object); });
      if (!meshes.length) return;
      let { view, buried } = chooseView(box, whole, meshes);
      const shells: Mesh[] = [];
      if (buried) {
        // 从哪边都看不见：把套着它的外壳变成透明罩，露出周围的件。
        const around = new Box3();
        root.traverse((object) => {
          if (object instanceof Mesh && !meshes.includes(object) && around.setFromObject(object).containsBox(box)) shells.push(object);
        });
        for (const mesh of shells) mesh.visible = false;
        ({ view } = chooseView(box, whole, meshes));
        for (const mesh of shells) mesh.visible = true;
      }
      const swapped = [...meshes, ...shells].map((mesh) => ({ mesh, material: mesh.material }));
      for (const mesh of shells) mesh.material = glass;
      const through = meshes.map((mesh) => {
        const copy = new Mesh(mesh.geometry, ghost);
        mesh.material = solid;
        mesh.renderOrder = copy.renderOrder = 1;
        mesh.add(copy);
        return copy;
      });
      focus = { bounds, view, swapped, through };
    };
    const locate = (next?: SceneBounds) => {
      if (!assembly) return;
      if (next) outline.box.set(new Vector3(...next.min), new Vector3(...next.max));
      outline.visible = false;
      if (next !== focus?.bounds) {
        release();
        if (next) highlight(next, outline.box, assembly);
      }
      outline.visible = Boolean(next) && !focus;
      const box = next ? outline.box : assembly;
      controls.target.copy(box.getCenter(new Vector3()));
      camera.position.copy(controls.target).addScaledVector(toEye(focus?.view ?? VIEWS[0]!), distanceTo(box, Boolean(focus)));
      controls.update();
      render();
    };
    scene.current = { marker: pin, locate, render };

    const resize = () => {
      const { clientWidth: width, clientHeight: height } = element;
      if (!width || !height) return;
      renderer.setSize(width, height, false);
      camera.aspect = width / height;
      camera.updateProjectionMatrix();
      const current = currentOptions.current;
      if (current.mode === "inspect") locate(current.bounds);
      else render();
    };
    const observer = new ResizeObserver(resize);
    observer.observe(element);

    let disposed = false;
    // 整个 GLB 一次读入；整机 GLB 的体积待实测。
    new GLTFLoader().load(
      url,
      (gltf) => {
        if (disposed) return;
        root.add(gltf.scene);
        assembly = new Box3().setFromObject(root);
        const size = assembly.getSize(new Vector3()).length() || 1;
        nearest = size / (mode === "inspect" ? 1e6 : 1000);
        camera.near = nearest;
        camera.far = size * 100;
        camera.updateProjectionMatrix();
        pin.scale.setScalar(size * 0.006);
        if (mode === "pick") setTree(assemblyTree(gltf.scene));
        resize();
        if (mode === "pick") locate();
        setLoading(false);
        onView?.(() => viewDirection(camera));
      },
      undefined,
      (failure) => {
        if (disposed) return;
        setError(errorText(failure));
        setLoading(false);
      },
    );

    const raycaster = new Raycaster();
    const pointer = new Vector2();
    let hovered: { mesh: Mesh; material: Material | Material[] } | undefined;
    let hoverFrame = 0;
    // 悬停在显示网格上逐帧做射线检测，没有加速结构；整机网格上是否卡顿待实测。
    const hover = () => {
      hoverFrame = 0;
      raycaster.setFromCamera(pointer, camera);
      const mesh = raycaster.intersectObject(root, true).find((hit) => hit.object instanceof Mesh)?.object as Mesh | undefined;
      if (mesh === hovered?.mesh) return;
      if (hovered) hovered.mesh.material = hovered.material;
      hovered = mesh && { mesh, material: mesh.material };
      if (mesh) mesh.material = HOVER;
      render();
    };
    const onMove = (event: PointerEvent) => {
      if (event.buttons) return;
      const ndc = toNdc(event.clientX, event.clientY, renderer.domElement.getBoundingClientRect());
      pointer.set(ndc.x, ndc.y);
      if (!hoverFrame) hoverFrame = requestAnimationFrame(hover);
    };
    let down: { x: number; y: number } | undefined;
    const onDown = (event: PointerEvent) => {
      down = event.button === 0 ? { x: event.clientX, y: event.clientY } : undefined;
    };
    const onUp = (event: PointerEvent) => {
      const start = down;
      down = undefined;
      if (!start || Math.hypot(event.clientX - start.x, event.clientY - start.y) > CLICK_SLOP) return;
      const current = currentOptions.current;
      if (current.mode === "pick") {
        current.onPick(solidCraftRay(camera, toNdc(event.clientX, event.clientY, renderer.domElement.getBoundingClientRect())));
      }
    };
    const canvas = renderer.domElement;
    if (mode === "pick") {
      canvas.addEventListener("pointermove", onMove);
      canvas.addEventListener("pointerdown", onDown);
      canvas.addEventListener("pointerup", onUp);
    }

    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      cancelAnimationFrame(hoverFrame);
      observer.disconnect();
      canvas.removeEventListener("pointermove", onMove);
      canvas.removeEventListener("pointerdown", onDown);
      canvas.removeEventListener("pointerup", onUp);
      controls.dispose();
      if (hovered) hovered.mesh.material = hovered.material;
      release();
      for (const material of [solid, ghost, glass]) material.dispose();
      world.traverse((object) => {
        if (!(object instanceof Mesh)) return;
        object.geometry.dispose();
        for (const material of [object.material].flat()) material.dispose();
      });
      outline.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      canvas.remove();
      scene.current = undefined;
      onView?.(undefined);
      setTree([]);
    };
  }, [url, mode, onView]);

  useEffect(() => {
    const current = scene.current;
    if (!current) return;
    if (mode === "inspect") {
      current.locate(bounds);
    } else {
      current.marker.visible = Boolean(point);
      if (point) current.marker.position.set(...point);
      current.render();
    }
  }, [mode, point, bounds, url]);

  return { host, tree, loading, error };
}

function Tree({ nodes }: { nodes: TreeNode[] }) {
  return <ul>
    {nodes.map((node) => <li key={node.id}>
      {node.children.length > 0
        ? <details><summary>{node.name}</summary><Tree nodes={node.children} /></details>
        : <span>{node.name}</span>}
    </li>)}
  </ul>;
}

/**
 * 工序配图旁的三维模型。悬停高亮只按显示网格；点击把视线交给 SolidCraft 拾取，
 * 选中哪个实例只认拾取结果，再由 `focusFor` 换成出图表单的焦点选项。`onView` 见 `useModelScene`。
 */
type ModelViewerProps = { projectId: string } & (
  { mode: "browse" } | {
    mode?: "pick";
    focusFor: (occurrence: string) => string | undefined;
    onFill: (option: string) => void;
    onView?: OnView;
  }
);

export function ModelViewer(props: ModelViewerProps) {
  const { projectId } = props;
  const browse = props.mode === "browse";
  const { status, error, running, busy, preparing, explicitlyOpened, prepare, reload } = useViewerStatus(projectId);
  // 命中结果记着拾取时的 STEP 摘要，模型换过就不再显示，免得把旧模型的实例填进表单。
  const [picked, setPicked] = useState<{ step: string; hit: PickHit | null }>();
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState("");
  const url = status?.model ? projectFileUrl(projectId, status.model) : undefined;
  const pickable = status?.session === "ready";
  const hit = picked && picked.step === status?.step ? picked.hit : undefined;

  async function pick(ray: Ray) {
    if (browse || !status || !pickable || picking) return;
    setPicking(true);
    setPickError("");
    try {
      setPicked({ step: status.step, hit: await pickInstance(projectId, { step: status.step, ...ray }) });
    } catch (failure) {
      setPickError(errorText(failure));
      if (failure instanceof ApiError && failure.status === 409) {
        setPicked(undefined);
        reload();
      }
    } finally {
      setPicking(false);
    }
  }

  const view = useModelScene(url, browse ? { mode: "inspect" }
    : { mode: "pick", onPick: (ray) => void pick(ray), point: hit?.point }, browse ? undefined : props.onView);
  const job = status?.job;
  const option = hit && !browse ? props.focusFor(hit.occurrence) : undefined;
  const ready = Boolean(status?.model && pickable);
  const canPrepare = !busy && !running && !preparing && !ready;

  return <section className="model-viewer" aria-label="三维模型">
    <div className="model-viewer-bar">
      {browse && !status && !error && <span role="status" className="text-sm text-muted-foreground"><Spinner aria-hidden="true" />读取三维模型状态</span>}
      {browse && !status && error && <Button type="button" size="sm" variant="outline" onClick={reload}>重试读取状态</Button>}
      {running && job?.state.kind === "running" && <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground" role="status"><Spinner />{job.state.stage}</span>}
      {!running && job?.state.kind === "failed" && <span className="text-sm text-destructive" role="alert">{job.state.reason}</span>}
      {busy && <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground" role="status"><Spinner />SolidCraft 正忙</span>}
      {view.loading && <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground" role="status"><Spinner />载入模型</span>}
      {picking && <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground" role="status"><Spinner />拾取中</span>}
      {(error || view.error || pickError) && <span className="text-sm text-destructive" role="alert">{error || view.error || pickError}</span>}
      <span className="model-viewer-spacer" />
      {status && ((!running && !busy && !ready) || explicitlyOpened) && <Button type="button" size="sm" variant="outline"
        className={browse ? "min-h-11 sm:min-h-8" : undefined}
        aria-disabled={!canPrepare} onClick={() => { if (canPrepare) void prepare(); }}>
        {ready ? "模型已打开" : preparing || running ? "正在打开模型" : "打开三维模型"}
      </Button>}
    </div>
    {url && <div className="model-viewer-body">
      <div className="model-viewer-stage" ref={view.host} data-pickable={!browse && pickable ? "true" : undefined} />
      {view.tree.length > 0 && <nav className="model-viewer-tree" aria-label="装配树"><Tree nodes={view.tree} /></nav>}
    </div>}
    {hit === null && <p className="model-viewer-hit" role="status">未命中</p>}
    {hit && !browse && <div className="model-viewer-hit" role="status">
      <strong>{hit.name ?? hit.occurrence}</strong>
      <code>{hit.occurrence}</code>
      {hit.body && <span>{hit.body}</span>}
      <Button type="button" size="sm" disabled={!option} onClick={() => option && props.onFill(option)}>填入焦点件</Button>
    </div>}
  </section>;
}

export function CadBoundsScene({ url, bounds, occurrence }: {
  url: string; bounds?: SceneBounds; occurrence?: string;
}) {
  const { host, loading, error } = useModelScene(url, { mode: "inspect", bounds });
  return <div className="relative min-h-0 min-w-0 overflow-hidden border bg-canvas">
    <div ref={host} role="img" aria-label={occurrence ? `实例 ${occurrence} 的装配范围` : "装配模型"}
      className="absolute inset-0 [&_canvas]:block [&_canvas]:size-full" hidden={Boolean(error)} />
    {loading && <div className="absolute inset-0 grid place-content-center bg-canvas">
      <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground"><Spinner aria-hidden="true" />载入三维模型</p>
    </div>}
    {error && <div className="absolute inset-0 grid place-content-center p-2 text-center">
      <p role="alert" className="text-sm text-destructive">无法载入三维模型</p>
    </div>}
  </div>;
}
