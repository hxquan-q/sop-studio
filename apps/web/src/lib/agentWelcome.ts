import type { JobDetail } from "./api";

export function agentWelcomeText(job: JobDetail | null, hasIngest: boolean, released = false): string {
  if (!job) {
    return hasIngest
      ? "正在解析已导入的 STP、BOM 和工艺路线文件。"
      : "我在等 STP、BOM 和工艺路线文件。附上文件后即可开始。";
  }

  const total = job.operations.length;
  const critical = job.operations.filter((operation) => operation.slice.is_critical_star).length;
  const generated = job.operations.filter((operation) => operation.generation?.state === "done").length;
  const signed = job.operations.filter(
    (operation) => Boolean(operation.signoff?.process_engineer && operation.signoff.quality_engineer),
  ).length;
  const suffix = released
    ? "，已放行"
    : job.blockers.length > 0
      ? `，阻塞 ${job.blockers.length} 项`
      : "";

  return `已打开作业 ${job.job_id}：${total} 道工序（★ ${critical}），已生成 ${generated}/${total}，已签署 ${signed}/${total}${suffix}。`;
}
