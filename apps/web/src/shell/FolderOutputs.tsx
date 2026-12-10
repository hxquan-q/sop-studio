import { FileSpreadsheet } from "lucide-react";
import { isOutput } from "@/lib/folder";
import type { FolderState } from "../model/FolderState";

/** 设置区里的「输出」：生成时写进文件夹的工作簿。 */
export function FolderOutputs({ state }: { state?: FolderState }) {
  const outputs = state ? state.files.filter((f) => isOutput(state, f)) : [];
  if (!state || !outputs.length) return null;
  return (
    <section aria-label="输出" className="flex min-w-0 flex-col">
      <h3 className="px-2 pt-2 pb-1 text-xs font-medium text-muted-foreground">输出</h3>
      <ul className="flex min-w-0 flex-col">
        {outputs.map((file) => (
          <li key={file.path} title={file.path}
            className="flex h-8 min-w-0 items-center gap-2 px-2 text-sm [&>svg]:size-4 [&>svg]:shrink-0">
            <FileSpreadsheet className="text-muted-foreground" />
            <span className="truncate">{file.path.slice(state.outputDir.length + 1)}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
