import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Box } from "lucide-react";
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
  Object3D,
  PerspectiveCamera,
  Raycaster,
  Scene,
  SphereGeometry,
  Vector2,
  Vector3,
  WebGLRenderer,
  type Material,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { ApiError, errorText, projectFileUrl } from "../../lib/api";
import { getViewer, getViewerJob, pickInstance, prepareViewer } from "../../lib/viewer";
import type { PickHit } from "../../model/PickHit";
import type { ViewerStatus } from "../../model/ViewerStatus";
import { assemblyTree, glbToSolidCraft, solidCraftRay, toNdc, viewDirection, type TreeNode, type Vec3 } from "./modelFrame";
import "./viewer.css";

/** 和出图默认视角一致。 */
const YAW = 0.6;
const PITCH = 0.55;
/** 按下到抬起移动不超过这么多像素算点击，否则是转动视角。 */
const CLICK_SLOP = 4;
const HOVER = new MeshStandardMaterial({ color: 0x4c8dff, emissive: 0x1d3f8f });

type Ray = { origin: Vec3; direction: Vec3 };
export type SceneBounds = { min: Vec3; max: Vec3 };
type OnView = (read: (() => Vec3) | undefined) => void;
type SceneOptions = {
  mode: "pick"; onPick: (ray: Ray) => void; point?: Vec3;
} | {
  mode: "inspect"; bounds?: SceneBounds;
};

function useViewerStatus(projectId: string) {
  const [status, setStatus] = useState<ViewerStatus>();
  const [error, setError] = useState("");
  const [version, setVersion] = useState(0);
  const [preparing, setPreparing] = useState(false);
  const [explicitlyOpened, setExplicitlyOpened] = useState(false);
  const preparingNow = useRef(false);
  const running = status?.job?.state.kind === "running" ? status.job.id : undefined;

  useEffect(() => {
    const controller = new AbortController();
    getViewer(projectId, controller.signal).then(
      (next) => { if (!controller.signal.aborted) setStatus(next); },
      (failure: unknown) => { if (!controller.signal.aborted) setError(errorText(failure)); },
    );
    return () => controller.abort();
  }, [projectId, version]);

  useEffect(() => {
    if (!running) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const job = await getViewerJob(running, controller.signal);
        if (controller.signal.aborted) return;
        if (job.state.kind === "running") {
          setStatus((current) => current && { ...current, job });
          timer = setTimeout(poll, 1500);
        } else {
          setVersion((value) => value + 1);
        }
      } catch (failure) {
        if (!controller.signal.aborted) setError(errorText(failure));
      }
    };
    timer = setTimeout(poll, 1500);
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [running]);

  // 会话被出图占着时隔一会儿再查，出图结束后自动变为可拾取或待打开。
  const busy = !running && status?.session === "busy";
  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(() => setVersion((value) => value + 1), 3000);
    return () => clearTimeout(timer);
  }, [busy, version]);

  async function prepare() {
    if (!status || busy || running || preparingNow.current) return;
    preparingNow.current = true;
    setPreparing(true);
    setExplicitlyOpened(true);
    setError("");
    try {
      const job = await prepareViewer(projectId);
      setStatus((current) => current && { ...current, job });
      if (job.state.kind === "done") setVersion((value) => value + 1);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      preparingNow.current = false;
      setPreparing(false);
    }
  }

  function reload() {
    setError("");
    setVersion((value) => value + 1);
  }

  return { status, error, running: Boolean(running), busy, preparing, explicitlyOpened, prepare, reload };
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
      renderer = new WebGLRenderer({ antialias: true });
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

    const controls = new OrbitControls(camera, renderer.domElement);
    let frame = 0;
    const render = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        renderer.render(world, camera);
      });
    };
    controls.addEventListener("change", render);
    let assembly: Box3 | undefined;
    const frameBox = (box: Box3) => {
      const center = box.getCenter(new Vector3());
      const size = box.getSize(new Vector3()).length() || 1;
      const vertical = Math.PI * camera.fov / 360;
      const halfFov = Math.atan(Math.tan(vertical) * Math.min(1, camera.aspect));
      // 框住包围盒外接球，取画面较窄轴的视角并留出边距。
      const fit = mode === "inspect" ? 0.55 / Math.sin(halfFov) : 1.4;
      const offset = new Vector3(
        -Math.sin(YAW) * Math.cos(PITCH),
        -Math.cos(YAW) * Math.cos(PITCH),
        Math.sin(PITCH),
      ).multiplyScalar(size * fit);
      camera.position.copy(center).add(offset);
      controls.target.copy(center);
      controls.update();
    };
    const locate = (next?: SceneBounds) => {
      if (!assembly) return;
      outline.visible = Boolean(next);
      if (next) outline.box.set(new Vector3(...next.min), new Vector3(...next.max));
      frameBox(next ? outline.box : assembly);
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
        camera.near = size / (mode === "inspect" ? 1e6 : 1000);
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


export function WorkbenchModelDialog({ projectId, disabled }: { projectId: string; disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <Button type="button" variant="ghost" size="sm" disabled={disabled}>
        <Box data-icon="inline-start" />三维模型
      </Button>
    </DialogTrigger>
    {open && <DialogContent showCloseButton={false}
      className="grid min-w-0 max-h-[calc(100dvh-1.5rem)] grid-rows-[auto_minmax(0,1fr)_auto] gap-0 overflow-hidden p-0 sm:max-w-3xl"
      onOpenAutoFocus={(event) => { event.preventDefault(); title.current?.focus(); }}>
      <header className="border-b px-4 py-3">
        <DialogTitle tabIndex={-1} ref={title} className="outline-none">工序三维模型</DialogTitle>
        <DialogDescription className="sr-only">查看当前项目的模型，不生成工序图。</DialogDescription>
      </header>
      <div className="min-h-0 overflow-y-auto overscroll-contain px-4 py-3">
        <ModelViewer projectId={projectId} mode="browse" />
      </div>
      <footer className="flex justify-end border-t bg-muted/30 px-4 py-2">
        <DialogClose asChild><Button type="button" variant="outline" size="sm" className="min-h-11 sm:min-h-8">返回纸面</Button></DialogClose>
      </footer>
    </DialogContent>}
  </Dialog>;
}
