import { useEffect, useRef } from "react";
import {
  Box3,
  Color,
  DirectionalLight,
  Group,
  HemisphereLight,
  Mesh,
  PerspectiveCamera,
  Scene,
  Sphere,
  Vector3,
  WebGLRenderer,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { errorText } from "../lib/api";
import { glbToSolidCraft } from "../pages/operation/modelFrame";
import { collectBodies, frameMeshes, selectBodies } from "./scene";

type Preset = "iso" | "front" | "top" | "fit";
type Viewport = { isolate: (paths: readonly string[]) => void; look: (preset: Preset) => void };

/** 可见物占画面较满一轴的比例。 */
const FILL = 0.88;
/** 从目标指向相机，SolidCraft 坐标，Z 轴朝上。俯视略偏离 Z 轴，画面上方才确定为 +Y。 */
const DIRECTIONS = {
  iso: new Vector3(-1, -1, 1).normalize(),
  front: new Vector3(0, -1, 0),
  top: new Vector3(0, -1e-4, 1).normalize(),
};

export function AssemblyScene({ url, paths, reset, preset, onReady, onError }: {
  url: string;
  paths: readonly string[];
  reset: number;
  preset: Preset;
  onReady: (bodies: number) => void;
  onError: (error: string) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const viewport = useRef<Viewport>(undefined);
  const latest = useRef({ paths, preset, onReady, onError });
  latest.current = { paths, preset, onReady, onError };
  const selection = JSON.stringify(paths);

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    let renderer: WebGLRenderer;
    try {
      renderer = new WebGLRenderer({ antialias: true });
    } catch (failure) {
      latest.current.onError(errorText(failure));
      return;
    }
    const canvas = renderer.domElement;
    canvas.setAttribute("role", "img");
    canvas.setAttribute("aria-label", "装配模型");
    element.appendChild(canvas);

    const world = new Scene();
    world.background = new Color(0xf4f5f7);
    const camera = new PerspectiveCamera(35, 1, 1, 1e7);
    camera.up.set(0, 0, 1);
    const sky = new HemisphereLight(0xffffff, 0x6b7280, 1.4);
    sky.position.set(0, 0, 1);
    const headlight = new DirectionalLight(0xffffff, 2.2);
    headlight.position.set(-0.5, 0.7, 0);
    headlight.target.position.set(0, 0, -1);
    camera.add(headlight, headlight.target);
    world.add(sky, camera);

    const controls = new OrbitControls(camera, canvas);
    const sphere = new Sphere();
    let visible: Mesh[] = [];
    let adjusted = false;
    let frame = 0;
    const draw = () => {
      cancelAnimationFrame(frame);
      frame = 0;
      if (visible.length) {
        // 平移后目标偏离光轴，裁剪面要按沿视线的深度计算。
        const distance = sphere.center.clone().sub(camera.position).dot(camera.getWorldDirection(new Vector3()));
        const radius = sphere.radius * 1.01;
        camera.near = Math.max(distance - radius, radius / 1000);
        camera.far = Math.max(distance + radius, camera.near * 2);
        camera.updateProjectionMatrix();
      }
      renderer.render(world, camera);
    };
    const requestDraw = () => { frame ||= requestAnimationFrame(draw); };
    const markAdjusted = () => { adjusted = true; };
    controls.addEventListener("change", requestDraw);
    controls.addEventListener("start", markAdjusted);

    const fit = (direction = camera.position.clone().sub(controls.target).normalize()) => {
      if (visible.length) {
        const tangent = Math.tan(camera.fov * Math.PI / 360) * FILL;
        const { position, target } = frameMeshes(visible, direction, camera.up, tangent * camera.aspect, tangent);
        camera.position.copy(position);
        controls.target.copy(target);
      } else {
        camera.position.copy(controls.target).add(direction);
      }
      controls.update();
      adjusted = false;
      requestDraw();
    };

    const resize = () => {
      const { clientWidth: width, clientHeight: height } = element;
      if (!width || !height) return;
      renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
      renderer.setSize(width, height, false);
      camera.aspect = width / height;
      camera.updateProjectionMatrix();
      if (visible.length && !adjusted) fit();
      // 改尺寸会清空画布，同步重画以免闪白。
      draw();
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(element);

    const abort = new AbortController();
    const load = async () => {
      const response = await fetch(url, { signal: abort.signal });
      if (!response.ok) throw new Error(`无法读取模型：HTTP ${response.status}`);
      const { scene } = await new GLTFLoader().parseAsync(await response.arrayBuffer(), "");
      if (abort.signal.aborted) return;
      const bodies = collectBodies(scene);
      const root = new Group();
      root.applyMatrix4(glbToSolidCraft());
      root.add(scene);
      root.updateMatrixWorld(true);
      world.add(root);

      const isolate = (wanted: readonly string[]) => {
        for (const mesh of visible) mesh.visible = false;
        visible = [];
        try {
          visible = selectBodies(bodies, wanted).flatMap((body) => body.meshes);
        } catch (failure) {
          requestDraw();
          latest.current.onError(errorText(failure));
          return;
        }
        const bounds = new Box3();
        for (const mesh of visible) {
          mesh.visible = true;
          bounds.union(new Box3().setFromObject(mesh));
        }
        bounds.getBoundingSphere(sphere);
        fit();
      };
      const look = (view: Preset) => fit(view === "fit" ? undefined : DIRECTIONS[view]);

      for (const body of bodies) for (const mesh of body.meshes) mesh.visible = false;
      const { preset: initial } = latest.current;
      look(initial === "fit" ? "iso" : initial);
      viewport.current = { isolate, look };
      latest.current.onReady(bodies.length);
      isolate(latest.current.paths);
    };
    load().catch((failure: unknown) => {
      if (!abort.signal.aborted) latest.current.onError(errorText(failure));
    });

    return () => {
      abort.abort();
      viewport.current = undefined;
      cancelAnimationFrame(frame);
      observer.disconnect();
      controls.dispose();
      world.traverse((object) => {
        if (!(object instanceof Mesh)) return;
        object.geometry.dispose();
        for (const material of [object.material].flat()) material.dispose();
      });
      renderer.dispose();
      renderer.forceContextLoss();
      canvas.remove();
    };
  }, [url]);

  useEffect(() => { viewport.current?.isolate(latest.current.paths); }, [selection]);
  useEffect(() => { viewport.current?.look(latest.current.preset); }, [reset]);

  return <div ref={host} className="absolute inset-0 overflow-hidden [&_canvas]:block [&_canvas]:size-full" />;
}
