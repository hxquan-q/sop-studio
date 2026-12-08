import { FileSpreadsheet } from "lucide-react";
import { SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarMenu, SidebarMenuItem } from "@/components/ui/sidebar";
import { isOutput } from "@/lib/folder";
import type { FolderState } from "../model/FolderState";

/** 项目栏里的「输出」：生成时写进文件夹的工作簿。 */
export function FolderOutputs({ state }: { state?: FolderState }) {
  const outputs = state ? state.files.filter((f) => isOutput(state, f)) : [];
  if (!state || !outputs.length) return null;
  return (
    <SidebarGroup>
      <SidebarGroupLabel>输出</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {outputs.map((file) => (
            <SidebarMenuItem key={file.path} title={file.path}
              className="flex h-8 items-center gap-2 px-2 text-sm [&>svg]:size-4 [&>svg]:shrink-0">
              <FileSpreadsheet className="text-muted-foreground" />
              <span className="truncate">{file.path.slice(state.outputDir.length + 1)}</span>
            </SidebarMenuItem>
          ))}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}
