import { Button, Spinner } from "@raystack/apsara";
import { useEffect, useRef, useState } from "react";
import {
  Box3,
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

function useViewerStatus(projectId: string) {
  const [status, setStatus] = useState<ViewerStatus>();
  const [error, setError] = useState("");
  const [version, setVersion] = useState(0);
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
    setError("");
    try {
      const job = await prepareViewer(projectId);
      setStatus((current) => current && { ...current, job });
    } catch (failure) {
      setError(errorText(failure));
    }
  }

  function reload() {
    setError("");
    setVersion((value) => value + 1);
  }

  return { status, error, running: Boolean(running), busy, prepare, reload };
}

/**
 * 载入 GLB 并接管画布：转动缩放、悬停高亮网格、点击时交出 SolidCraft 坐标下的视线。
 * 模型载入后经 `onView` 交出读取当前观察方向的函数，卸载时交出 `undefined`。
 */
function useModelScene(
  url: string | undefined,
  onClick: (ray: Ray) => void,
  marker: Vec3 | undefined,
  onView: ((read: (() => Vec3) | undefined) => void) | undefined,
) {
  const host = useRef<HTMLDivElement>(null);
  const [tree, setTree] = useState<TreeNode[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const click = useRef(onClick);
  click.current = onClick;
  const view = useRef(onView);
  view.current = onView;
  const scene = useRef<{ marker: Mesh; render: () => void }>(undefined);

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
    scene.current = { marker: pin, render };

    const resize = () => {
      const { clientWidth: width, clientHeight: height } = element;
      if (!width || !height) return;
      renderer.setSize(width, height, false);
      camera.aspect = width / height;
      camera.updateProjectionMatrix();
      render();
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
        const box = new Box3().setFromObject(root);
        const center = box.getCenter(new Vector3());
        const size = box.getSize(new Vector3()).length() || 1;
        camera.near = size / 1000;
        camera.far = size * 100;
        const offset = new Vector3(
          -Math.sin(YAW) * Math.cos(PITCH),
          -Math.cos(YAW) * Math.cos(PITCH),
          Math.sin(PITCH),
        ).multiplyScalar(size * 1.4);
        camera.position.copy(center).add(offset);
        camera.updateProjectionMatrix();
        controls.target.copy(center);
        controls.update();
        pin.scale.setScalar(size * 0.006);
        setTree(assemblyTree(gltf.scene));
        setLoading(false);
        resize();
        view.current?.(() => viewDirection(camera));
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
      click.current(solidCraftRay(camera, toNdc(event.clientX, event.clientY, renderer.domElement.getBoundingClientRect())));
    };
    const canvas = renderer.domElement;
    canvas.addEventListener("pointermove", onMove);
    canvas.addEventListener("pointerdown", onDown);
    canvas.addEventListener("pointerup", onUp);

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
      renderer.dispose();
      renderer.forceContextLoss();
      canvas.remove();
      scene.current = undefined;
      view.current?.(undefined);
      setTree([]);
    };
  }, [url]);

  useEffect(() => {
    const current = scene.current;
    if (!current) return;
    current.marker.visible = Boolean(marker);
    if (marker) current.marker.position.set(...marker);
    current.render();
  }, [marker, loading]);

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
export function ModelViewer({ projectId, focusFor, onFill, onView }: {
  projectId: string;
  focusFor: (occurrence: string) => string | undefined;
  onFill: (option: string) => void;
  onView?: (read: (() => Vec3) | undefined) => void;
}) {
  const { status, error, running, busy, prepare, reload } = useViewerStatus(projectId);
  // 命中结果记着拾取时的 STEP 摘要，模型换过就不再显示，免得把旧模型的实例填进表单。
  const [picked, setPicked] = useState<{ step: string; hit: PickHit | null }>();
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState("");
  const url = status?.model ? projectFileUrl(projectId, status.model) : undefined;
  const pickable = status?.session === "ready";
  const hit = picked && picked.step === status?.step ? picked.hit : undefined;

  async function pick(ray: Ray) {
    if (!status || !pickable || picking) return;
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

  const view = useModelScene(url, (ray) => void pick(ray), hit?.point, onView);
  const job = status?.job;
  const option = hit ? focusFor(hit.occurrence) : undefined;
  const ready = Boolean(status?.model && pickable);

  return <section className="model-viewer" aria-label="三维模型">
    <div className="model-viewer-bar">
      {running && job?.state.kind === "running" && <span className="flow-status" role="status"><Spinner size={2} />{job.state.stage}</span>}
      {!running && job?.state.kind === "failed" && <span className="flow-error" role="alert">{job.state.reason}</span>}
      {busy && <span className="flow-status" role="status"><Spinner size={2} />SolidCraft 正忙</span>}
      {view.loading && <span className="flow-status" role="status"><Spinner size={2} />载入模型</span>}
      {picking && <span className="flow-status" role="status"><Spinner size={2} />拾取中</span>}
      {(error || view.error || pickError) && <span className="flow-error" role="alert">{error || view.error || pickError}</span>}
      <span className="model-viewer-spacer" />
      {status && !running && !busy && !ready && <Button type="button" size="small" variant="outline" onClick={() => void prepare()}>打开三维模型</Button>}
    </div>
    {url && <div className="model-viewer-body">
      <div className="model-viewer-stage" ref={view.host} data-pickable={pickable ? "true" : undefined} />
      {view.tree.length > 0 && <nav className="model-viewer-tree" aria-label="装配树"><Tree nodes={view.tree} /></nav>}
    </div>}
    {hit === null && <p className="model-viewer-hit" role="status">未命中</p>}
    {hit && <div className="model-viewer-hit" role="status">
      <strong>{hit.name ?? hit.occurrence}</strong>
      <code>{hit.occurrence}</code>
      {hit.body && <span>{hit.body}</span>}
      <Button type="button" size="small" disabled={!option} onClick={() => option && onFill(option)}>填入焦点件</Button>
    </div>}
  </section>;
}
