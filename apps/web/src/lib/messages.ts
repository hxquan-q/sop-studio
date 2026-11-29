/**
 * Chinese display text for the orchestrator's English blockers, gate reasons and error codes.
 * Patterns mirror services/orchestrator/src/server.ts and guardrails.ts; an unmatched string is
 * shown verbatim so nothing the server says is ever hidden.
 */

type Rule = [RegExp, (...groups: string[]) => string];

const BLOCKER_RULES: Rule[] = [
  [/^(.+): agent generation in progress$/, (op) => `${op}：智能体正在生成作业内容`],
  [/^(.+): unresolved ambiguity_flag$/, (op) => `${op}：存在未消除的歧义标记`],
  [/^(.+): unresolved quality_flags \[(.*)\]$/, (op, flags) => `${op}：存在未消除的质量标记（${flags}）`],
  [/^(.+): guardrail scorecard G1-G4 not all passed$/, (op) => `${op}：G1–G4 门禁未全部通过`],
  [/^(.+): critical ★ station requires dual engineer sign-off$/, (op) => `${op}：★ 关键工位需工艺与质量双人会签`],
];

const REASON_RULES: Rule[] = [
  [/^Missing active part '(.+)' \((.+)\)$/, (name, code) => `说明中缺少活动零件「${name}」（${code}）`],
  [/^Missing exact BOM quantity '(.+)' for part '(.+)'$/, (qty, code) => `说明中缺少零件 ${code} 的 BOM 数量 ${qty}`],
  [/^Forbidden vague process word '(.+)' detected$/, (word) => `出现禁用的模糊工艺词「${word}」`],
  [/^Missing authorized torque specification '(.+)'$/, (spec) => `缺少授权扭矩规格 ${spec}`],
  [/^Missing authorized driver bit '(.+)'$/, (bit) => `缺少授权批头 ${bit}`],
  [/^Soldering step must specify/, () => "焊接工步须写明 430±20 ℃ 与 3–5 s"],
  [/^4310 flange step must specify/, () => "4310 法兰工步须写明两段扭矩 7±0.5 与 26±1 kgf.cm"],
  [/^PIM test step must include/, () => "互调测试工步须写明 2×43 dBm / ≥109 dBm 阈值"],
  [/^Callout anchor '(.+)' is occluded/, (id) => `标注 ${id} 的锚点被遮挡，且未启用剖切`],
  [/^Detected (\d+) leader-line segment crossing/, (count) => `引线交叉 ${count} 处（须为 0）`],
  [/^Callout box '(.+)' overlaps an active/, (id) => `标注框 ${id} 与新装零件包围盒重叠`],
  [/^VLM clarity judge rejected/, () => "VLM 清晰度评审未通过"],
];

const ERROR_CODES: Record<string, string> = {
  UNAUTHORIZED: "编排服务拒绝访问（鉴权失败）",
  JOB_EXISTS: "作业号已存在",
  INVALID_IDENTIFIER: "作业号、产品编码和 BOM 版本只能包含字母、数字、. _ -，且不能以 . 开头或结尾",
  DUPLICATE_OP_CODE: "工步号重复",
  INVALID_ROUTING_STEPS: "工艺路线数据不完整，无法分配物料",
  JOB_NOT_FOUND: "找不到该作业",
  OP_NOT_FOUND: "找不到该工步",
  INVALID_CHAT: "消息不能为空",
  CONTEXT_BUDGET_EXCEEDED: "消息过长，超出单工序上下文预算",
  AGENT_BAD_REPLY: "智能体回复格式异常，请重试",
  AGENT_UNAVAILABLE: "智能体调用失败，请检查 Pi 的模型与认证配置",
  MODELS_UNAVAILABLE: "读取本机 Pi 模型目录失败",
  MODEL_NOT_FOUND: "所选模型不存在，请重新拉取模型列表",
  INVALID_MODEL_SELECTION: "请选择提供方和模型",
  STREAM_INCOMPLETE: "流式响应中断，未收到完整结果",
  GENERATION_IN_PROGRESS: "该工步正在由智能体生成，完成后再签字",
  EXPORT_IN_PROGRESS: "导出正在进行，完成后才能修改或签核",
  BOTH_ENGINEER_SIGNATURES_REQUIRED: "需要同时填写工艺与质量工程师",
  CLEAR_FLAGS_REASON_REQUIRED: "清除质量标记必须填写处理原因",
  RELEASE_GATE_LOCKED: "放行门禁锁定",
  "guardrail scorecard rejected the edit": "改动未通过 G1–G4 门禁校验",
  "runtime transport is not ready": "尚未连接编排服务",
  "No API key found for the selected model": "所选模型未配置 API Key，请在设置页检查 Pi 认证",
  "no job loaded": "还没有打开作业",
};

function applyRules(text: string, rules: Rule[]): string {
  for (const [pattern, render] of rules) {
    const match = pattern.exec(text);
    if (match) return render(...match.slice(1));
  }
  return text;
}

export function translateBlocker(blocker: string): string {
  return applyRules(blocker, BLOCKER_RULES);
}

export function translateReason(reason: string): string {
  return applyRules(reason, REASON_RULES);
}

/** Store errors are `CODE` or `CODE: blocker; blocker` (see workbench.ts errorMessage). */
export function translateError(error: string): string {
  const split = error.indexOf(": ");
  const code = split === -1 ? error : error.slice(0, split);
  const label = ERROR_CODES[code];
  if (!label) return error;
  if (split === -1) return label;
  const details = error
    .slice(split + 2)
    .split("; ")
    .map(translateBlocker)
    .join("；");
  return `${label}：${details}`;
}
