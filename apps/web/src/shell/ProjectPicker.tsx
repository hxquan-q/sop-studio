import { Check, ChevronsUpDown, FolderKanban, FolderOpen, PencilLine } from "lucide-react";
import { useId, useRef } from "react";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { SidebarMenuButton } from "@/components/ui/sidebar";
import type { Project } from "../model/Project";

type ProjectPickerProps = {
  projects?: readonly Project[];
  active?: Project;
  activeId?: string;
  onSelectProject?: (id: string) => void;
  onEditProject?: (opener?: HTMLElement) => void;
  onOpenFolder?: (opener?: HTMLElement) => void;
};

const rowClass = "min-h-8 pointer-coarse:min-h-10";

export function ProjectPicker({
  projects, active, activeId, onSelectProject, onEditProject, onOpenFolder,
}: ProjectPickerProps) {
  const opener = useRef<HTMLButtonElement>(null);
  const projectHeading = useId();
  if (!projects?.length) {
    return (
      <SidebarMenuButton size="lg" className="border border-dashed" onClick={(event) => onOpenFolder?.(event.currentTarget)}>
        <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted">
          <FolderOpen className="size-4" />
        </span>
        <span className="font-medium">打开文件夹</span>
      </SidebarMenuButton>
    );
  }

  const subtitle = active?.folder ?? [active?.model, active?.revision].filter(Boolean).join(" · ");

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <SidebarMenuButton ref={opener} size="lg" aria-label="切换项目" title={active?.folder}
          className="border bg-background shadow-xs data-[state=open]:bg-sidebar-accent">
          <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary-soft text-primary">
            <FolderKanban className="size-4" />
          </span>
          <span className="grid min-w-0 flex-1 leading-tight">
            <span className="truncate font-medium">{active?.name ?? "选择项目"}</span>
            {subtitle && <span className="truncate font-mono text-xs text-muted-foreground">{subtitle}</span>}
          </span>
          <ChevronsUpDown className="ml-auto shrink-0 text-muted-foreground" />
        </SidebarMenuButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" collisionPadding={8}
        className="grid min-w-60 grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden [@media(max-height:18rem)]:block [@media(max-height:18rem)]:overscroll-contain [@media(max-height:18rem)]:overflow-y-auto">
        <DropdownMenuLabel id={projectHeading}>项目</DropdownMenuLabel>
        <DropdownMenuGroup aria-labelledby={projectHeading}
          className="min-h-0 overscroll-contain overflow-y-auto [scrollbar-gutter:stable] [@media(max-height:18rem)]:overflow-visible">
          {projects.map((project) => (
            <DropdownMenuItem key={project.id} onSelect={() => onSelectProject?.(project.id)}
              aria-current={project.id === activeId || undefined} className={rowClass}>
              <FolderKanban />
              <span className="min-w-0 flex-1 truncate" title={project.name}>{project.name}</span>
              {project.id === activeId && <Check />}
            </DropdownMenuItem>
          ))}
        </DropdownMenuGroup>
        {(onEditProject || onOpenFolder) && (
          <DropdownMenuGroup aria-label="项目操作" className="mt-1 border-t pt-1">
            {onEditProject && (
              <DropdownMenuItem className={rowClass} onSelect={() => onEditProject(opener.current ?? undefined)}>
                <PencilLine />项目信息
              </DropdownMenuItem>
            )}
            {onOpenFolder && (
              <DropdownMenuItem className={rowClass} onSelect={() => onOpenFolder(opener.current ?? undefined)}>
                <FolderOpen />打开文件夹
              </DropdownMenuItem>
            )}
          </DropdownMenuGroup>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
