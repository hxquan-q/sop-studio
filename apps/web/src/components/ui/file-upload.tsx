// Source: https://ui.aceternity.com/registry/file-upload.json — Aceternity UI free component, adapted without extra dependencies.
import { motion, useReducedMotion } from "motion/react";
import { useRef, useState, type ChangeEvent, type DragEvent, type ReactNode } from "react";

export function FileUpload({ onChange, children }: { onChange: (files: File[]) => void; children?: ReactNode }) {
  const input = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const reduce = useReducedMotion();
  function accept(files: FileList | File[]) {
    if (files.length) onChange(Array.from(files));
  }
  function onInput(event: ChangeEvent<HTMLInputElement>) {
    accept(event.currentTarget.files ?? []);
    event.currentTarget.value = "";
  }
  function onDrop(event: DragEvent<HTMLDivElement>) {
    event.preventDefault();
    setDragging(false);
    accept(event.dataTransfer.files);
  }
  return (
    <motion.div
      className="agent-upload-zone"
      data-dragging={dragging || undefined}
      onClick={() => input.current?.click()}
      onDragOver={(event) => { event.preventDefault(); setDragging(true); }}
      onDragLeave={() => setDragging(false)}
      onDrop={onDrop}
      whileHover={reduce ? undefined : { scale: 1.005 }}
      transition={{ duration: 0.2 }}
    >
      <input ref={input} hidden type="file" multiple aria-label="选择导入文件" onChange={onInput} />
      {children}
    </motion.div>
  );
}
