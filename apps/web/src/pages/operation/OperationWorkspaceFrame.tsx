import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

type OperationWorkspaceFrameProps = {
  navigation?: ReactNode;
  children: ReactNode;
};

export function OperationWorkspaceFrame({ navigation, children }: OperationWorkspaceFrameProps) {
  return (
    <div
      data-operation-workspace
      className={cn(
        "@container/opmain grid h-full min-h-0 min-w-0 grid-rows-[minmax(0,1fr)] overflow-clip",
        navigation ? "grid-cols-[248px_minmax(0,1fr)]" : "grid-cols-[minmax(0,1fr)]",
      )}
    >
      {navigation}
      <div className="grid min-h-0 min-w-0 grid-cols-[minmax(0,1fr)_auto] grid-rows-[auto_minmax(0,1fr)]">
        {children}
      </div>
    </div>
  );
}
