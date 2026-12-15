import { cjk } from "@streamdown/cjk";
import { Streamdown, type StreamdownTranslations } from "streamdown";
import { cn } from "@/lib/utils";

const plugins = { cjk };

const translations: Partial<StreamdownTranslations> = {
  close: "关闭",
  copied: "已复制",
  copyCode: "复制代码",
  copyLink: "复制链接",
  copyTable: "复制表格",
  copyTableAsCsv: "复制为 CSV",
  copyTableAsMarkdown: "复制为 Markdown",
  copyTableAsTsv: "复制为 TSV",
  downloadFile: "下载",
  downloadTable: "下载表格",
  exitFullscreen: "退出全屏",
  openLink: "打开链接",
  viewFullscreen: "全屏",
};

const controls = { table: { copy: true, download: false, fullscreen: false }, code: { copy: true, download: false } };

// Streamdown 默认标题到 text-3xl；工作台最大的字是 text-base（DESIGN.md）。
const headings = "[&_:is(h1,h2)]:text-base [&_:is(h3,h4,h5,h6)]:text-sm [&_:is(h1,h2,h3,h4,h5,h6)]:mt-5 [&_:is(h1,h2,h3,h4,h5,h6)]:mb-1.5";

/** Agent 回复：GFM（表格、列表、代码块），中文标点按 CJK 规则断开强调。 */
export function Markdown({ children, streaming = false, className }: {
  children: string;
  /** 还在写，末尾带光标，未闭合的语法按写完处理。 */
  streaming?: boolean;
  className?: string;
}) {
  return (
    <Streamdown
      className={cn("text-sm leading-relaxed text-foreground [&>*:first-child]:mt-0 [&>*:last-child]:mb-0", headings, className)}
      mode={streaming ? "streaming" : "static"}
      isAnimating={streaming}
      caret={streaming ? "block" : undefined}
      plugins={plugins}
      controls={controls}
      lineNumbers={false}
      translations={translations}
      linkSafety={{ enabled: false }}
    >
      {children}
    </Streamdown>
  );
}
