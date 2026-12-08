import { Button, Spinner } from "@raystack/apsara";
import { useEffect, useState, type FormEvent } from "react";
import { errorText, getImport, newProject } from "../lib/api";
import { cancelImport } from "../lib/chat";
import type { ImportJob } from "../model/ImportJob";
import type { Layout } from "../model/Layout";
import type { ProjectMeta } from "../model/ProjectMeta";

const fileFields = [
  { name: "route", label: "工艺路线", accept: ".csv,.xls,.xlsx" },
  { name: "bom", label: "生产 BOM", accept: ".xls,.xlsx" },
  { name: "step", label: "STEP 装配", accept: ".step,.stp" },
] as const;

export function NewProjectForm({ layouts, onCancel, onCreated }: {
  layouts: readonly Layout[];
  onCancel: () => void;
  onCreated: (id: string) => void;
}) {
  const choosesLayout = layouts.length > 1;
  const [uploading, setUploading] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [job, setJob] = useState<ImportJob>();
  const [error, setError] = useState("");
  const [pollError, setPollError] = useState("");
  const runningId = job?.state.kind === "running" ? job.id : undefined;
  const busy = uploading || Boolean(runningId);

  async function onCancelImport() {
    if (!runningId || cancelling) return;
    setCancelling(true);
    setError("");
    try {
      const next = await cancelImport(runningId) as ImportJob;
      setJob(next);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setCancelling(false);
    }
  }

  useEffect(() => {
    if (!runningId || pollError) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const next = await getImport(runningId, controller.signal);
        if (controller.signal.aborted) return;
        setJob(next);
        if (next.state.kind === "done") onCreated(next.projectId);
        else if (next.state.kind === "running") timer = setTimeout(poll, 1200);
      } catch (failure) {
        if (!controller.signal.aborted) setPollError(errorText(failure));
      }
    };
    timer = setTimeout(poll, 1200);
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [runningId, pollError, onCreated]);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = new FormData(event.currentTarget);
    const value = (field: keyof ProjectMeta) => String(form.get(field) ?? "").trim();
    const meta = { id: value("id"), name: value("name"), model: value("model"), revision: value("revision") };
    const layoutId = choosesLayout ? String(form.get("layoutId") ?? "") : undefined;
    const route = form.get("route");
    const bom = form.get("bom");
    const step = form.get("step");
    setJob(undefined);
    setError("");
    if (Object.values(meta).some((value) => !value) || layoutId === "") {
      setError("请填写完整的项目信息");
      return;
    }
    if (!(route instanceof File && route.size && bom instanceof File && bom.size && step instanceof File && step.size)) {
      setError("请选择非空的工艺路线、生产 BOM 和 STEP 文件");
      return;
    }
    setUploading(true);
    try {
      const started = await newProject(meta, { route, bom, step }, layoutId);
      if (started.state.kind === "done") onCreated(started.projectId);
      else setJob(started);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setUploading(false);
    }
  }

  return (
    <div className="new-project">
      <form className="new-project-form" onSubmit={submit}>
        <h1>新建项目</h1>
        <fieldset className="flow-fields" disabled={busy}>
          <legend>项目信息</legend>
          <div className="flow-grid">
            <label>项目编号<input name="id" pattern="[A-Za-z0-9_\-][A-Za-z0-9._\-]*" title="字母、数字、点、下划线或短横线，不能以点开头" required autoFocus /></label>
            <label>产品名称<input name="name" required /></label>
            <label>型号或图号<input name="model" required /></label>
            <label>文件版本<input name="revision" required /></label>
          </div>
          {choosesLayout && (
            <label>版式<select name="layoutId" required defaultValue="">
              <option value="" disabled>请选择</option>
              {layouts.map((layout) => <option key={layout.id} value={layout.id}>{layout.name} · {layout.id}</option>)}
            </select></label>
          )}
        </fieldset>
        <fieldset className="flow-fields" disabled={busy}>
          <legend>原件</legend>
          {fileFields.map(({ name, label, accept }) => (
            <label key={name} className="source-file">{label}<input name={name} type="file" accept={accept} required /></label>
          ))}
        </fieldset>
        {busy && !pollError && (
          <div className="flow-status" role="status">
            <Spinner size={2} />
            {uploading ? "正在上传原件…" : job?.state.kind === "running" ? job.state.stage : "正在建项…"}
          </div>
        )}
        {(error || pollError || job?.state.kind === "failed" || job?.state.kind === "cancelled") && (
          <p className="flow-error" role="alert">
            {error || (pollError ? `无法查询导入进度：${pollError}` : job?.state.kind === "failed" ? job.state.reason : "导入已取消")}
          </p>
        )}
        <div className="flow-actions">
          {pollError ? (
            <Button type="button" onClick={() => setPollError("")}>继续查询</Button>
          ) : runningId ? (
            <Button type="button" variant="outline" disabled={cancelling} onClick={() => void onCancelImport()}>
              {cancelling ? "正在取消…" : "取消导入"}
            </Button>
          ) : (
            <Button type="submit" disabled={busy}>开始导入</Button>
          )}
          <Button type="button" variant="outline" disabled={busy && !pollError} onClick={onCancel}>返回项目</Button>
        </div>
      </form>
    </div>
  );
}
