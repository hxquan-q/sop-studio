import { Button, Field as ApsaraField } from "@raystack/apsara";
import { Box, FileSpreadsheet, ListOrdered } from "lucide-react";
import { useRef, useState, type DragEvent, type ReactNode } from "react";
import type { FileKey } from "../lib/agentFileSlots";

export type { FileKey } from "../lib/agentFileSlots";

export interface FileSlotSpec {
  key: FileKey;
  label: string;
  accept: string;
  icon: ReactNode;
}

export const FILE_SLOTS: FileSlotSpec[] = [
  { key: "stp", label: "3D 模型", accept: ".stp,.step", icon: <Box size={22} strokeWidth={1.5} /> },
  {
    key: "routing",
    label: "工艺路线",
    accept: ".xlsx,.xlsm,.xls,.csv,.tsv,.txt,.md",
    icon: <ListOrdered size={22} strokeWidth={1.5} />,
  },
  { key: "bom", label: "生产 BOM", accept: ".xls", icon: <FileSpreadsheet size={22} strokeWidth={1.5} /> },
];

export function Field({ label, required, children }: { label: string; required?: boolean; children: ReactNode }) {
  return (
    <ApsaraField className="field" label={label} required={Boolean(required)}>
      {children}
    </ApsaraField>
  );
}

export function FileSlot({
  slot,
  file,
  disabled,
  onPick,
}: {
  slot: FileSlotSpec;
  file: File | null;
  disabled: boolean;
  onPick: (file: File) => void;
}) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [dragging, setDragging] = useState(false);

  function onDrop(event: DragEvent<HTMLButtonElement>) {
    event.preventDefault();
    setDragging(false);
    const dropped = event.dataTransfer.files[0];
    if (dropped && !disabled) onPick(dropped);
  }

  return (
    <>
      <Button
        type="button"
        variant="outline"
        className="file-slot"
        data-dragging={dragging || undefined}
        data-filled={file ? true : undefined}
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
        onDragOver={(event) => {
          event.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
      >
        <span className="file-slot-icon" aria-hidden>
          {slot.icon}
        </span>
        <span className="file-slot-text">
          <span className="file-slot-label">{slot.label}</span>
          <span className="file-slot-name">{file ? file.name : "拖入或点击选择"}</span>
        </span>
      </Button>
      <input
        ref={inputRef}
        type="file"
        accept={slot.accept}
        hidden
        onChange={(event) => {
          const picked = event.target.files?.[0];
          if (picked) onPick(picked);
          event.target.value = "";
        }}
      />
    </>
  );
}
