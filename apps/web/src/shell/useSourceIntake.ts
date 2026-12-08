import { useRef, useState } from "react";
import { errorText } from "../lib/api";

export type IntakeFile = { id: number; file: File };

export function repeatedFiles(entries: readonly IntakeFile[]) {
  const seen = new Set<string>();
  const repeated = new Set<string>();
  for (const { file } of entries) {
    const name = file.name.toLowerCase();
    if (seen.has(name)) repeated.add(name);
    seen.add(name);
  }
  return repeated;
}

export type SourceIntake = ReturnType<typeof useSourceIntake>;

/** 未发送的原件只保存在当前项目内存；切换画布不会清除它们。 */
export function useSourceIntake(upload: (files: readonly File[]) => Promise<void>) {
  const [files, setFiles] = useState<IntakeFile[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [placed, setPlaced] = useState(0);
  const sequence = useRef(0);
  const sending = useRef(false);

  function add(selection: readonly File[]) {
    if (sending.current || !selection.length) return;
    const additions = selection.map((file) => ({ id: ++sequence.current, file }));
    setFiles((previous) => [...previous, ...additions]);
    setError("");
    setPlaced(0);
  }

  function remove(id: number) {
    if (sending.current) return;
    setFiles((previous) => previous.filter((entry) => entry.id !== id));
    setError("");
  }

  async function submit() {
    if (sending.current || !files.length || repeatedFiles(files).size) return;
    sending.current = true;
    setPending(true);
    setError("");
    try {
      await upload(files.map(({ file }) => file));
      setPlaced(files.length);
      setFiles([]);
    } catch (e) {
      setError(errorText(e));
    } finally {
      sending.current = false;
      setPending(false);
    }
  }

  return { files, pending, error, placed, add, remove, submit };
}
