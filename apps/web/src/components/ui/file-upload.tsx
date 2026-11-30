// Source: https://ui.aceternity.com/registry/file-upload.json | Aceternity UI free component; registry has no SPDX license.
"use client";
import { cn } from "../../lib/utils";
import { useState, type ReactNode } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Upload } from "lucide-react";
import { useDropzone } from "react-dropzone";

const mainVariant = {
  initial: {
    x: 0,
    y: 0,
  },
  animate: {
    x: 20,
    y: -20,
    opacity: 0.9,
  },
};

const secondaryVariant = {
  initial: {
    opacity: 0,
  },
  animate: {
    opacity: 1,
  },
};

export const FileUpload = ({ onChange, children, files: controlledFiles, compact = false, className }: {
  onChange?: (files: File[]) => void;
  children?: ReactNode;
  files?: File[];
  compact?: boolean;
  className?: string;
}) => {
  const [localFiles, setLocalFiles] = useState<File[]>([]);
  const files = controlledFiles ?? localFiles;
  const reduce = useReducedMotion();

  const handleFileChange = (newFiles: File[]) => {
    if (controlledFiles === undefined) setLocalFiles((previous) => [...previous, ...newFiles]);
    onChange?.(newFiles);
  };

  const { getRootProps, getInputProps, isDragActive, open } = useDropzone({
    multiple: true,
    noClick: true,
    onDrop: handleFileChange,
  });

  return (
    <div
      data-agent-file-upload
      className={cn("w-full", className)}
      {...getRootProps({ role: "button", tabIndex: 0, "aria-label": "上传文件" })}
    >
      <motion.div
        onClick={open}
        whileHover={reduce ? undefined : "animate"}
        transition={{ duration: reduce ? 0 : 0.2 }}
        className={cn("group/file relative block w-full cursor-pointer overflow-hidden rounded-lg p-4", compact && "agent-chat-file-upload-compact")}
      >
        <input {...getInputProps({ id: "file-upload-handle", "aria-label": "选择上传文件" })} />
        {compact ? null : (
          <div className="absolute inset-0 [mask-image:radial-gradient(ellipse_at_center,white,transparent)]">
            <GridPattern />
          </div>
        )}
        <div className={cn("flex flex-col items-center justify-center", compact && "agent-chat-upload-content")}>
          <p className={cn("relative z-20 font-sans text-sm font-bold text-text", compact && "agent-chat-upload-label")}>
            {compact ? <Upload className="h-4 w-4 shrink-0 text-accent" aria-hidden="true" /> : null}
            {children ?? "上传文件"}
          </p>
          <p className={cn("relative z-20 mt-2 font-sans text-xs font-normal text-text/70", compact && "agent-chat-upload-hint")}>
            {isDragActive ? "松开以添加文件" : "拖放或点击选择文件"}
          </p>
          <div className={cn("relative mx-auto mt-10 w-full max-w-xl", compact && "agent-chat-upload-file-list")}>
            {!compact && files.length > 0 &&
              files.map((file, idx) => (
                <motion.div
                  key={"file" + idx}
                  layoutId={idx === 0 ? "file-upload" : "file-upload-" + idx}
                  layout={!reduce}
                  className={cn(
                    "relative z-40 mx-auto mt-4 flex w-full flex-col items-start justify-start overflow-hidden rounded-md bg-surface p-4 md:h-24",
                    "shadow-sm",
                  )}
                >
                  <div className="flex w-full items-center justify-between gap-4">
                    <motion.p
                      initial={reduce ? false : { opacity: 0 }}
                      animate={{ opacity: 1 }}
                      transition={{ duration: reduce ? 0 : 0.2 }}
                      layout
                      className="max-w-xs truncate text-sm text-text"
                    >
                      {file.name}
                    </motion.p>
                    <motion.p
                      initial={reduce ? false : { opacity: 0 }}
                      animate={{ opacity: 1 }}
                      transition={{ duration: reduce ? 0 : 0.2 }}
                      layout
                      className="w-fit shrink-0 rounded-lg border border-border px-2 py-1 text-xs text-text"
                    >
                      {(file.size / (1024 * 1024)).toFixed(2)} MB
                    </motion.p>
                  </div>

                  <div className="mt-2 flex w-full flex-col items-start justify-between text-xs text-text/70 md:flex-row md:items-center">
                    <motion.p
                      initial={reduce ? false : { opacity: 0 }}
                      animate={{ opacity: 1 }}
                      transition={{ duration: reduce ? 0 : 0.2 }}
                      layout
                      className="rounded-md bg-border/20 px-1 py-0.5"
                    >
                      {file.type}
                    </motion.p>

                    <motion.p
                      initial={reduce ? false : { opacity: 0 }}
                      animate={{ opacity: 1 }}
                      transition={{ duration: reduce ? 0 : 0.2 }}
                      layout
                    >
                      修改于{" "}
                      {new Date(file.lastModified).toLocaleDateString()}
                    </motion.p>
                  </div>
                </motion.div>
              ))}
            {!compact && !files.length && (
              <motion.div
                layoutId="file-upload"
                layout={!reduce}
                variants={mainVariant}
                transition={{
                  duration: reduce ? 0 : 0.2,
                  ease: "easeOut",
                }}
                className={cn(
                  "relative z-40 mx-auto mt-4 flex h-32 w-full max-w-[8rem] items-center justify-center rounded-md bg-surface group-hover/file:shadow-2xl",
                  "shadow-[0px_10px_50px_color-mix(in_srgb,var(--sop-ink)_10%,transparent)]",
                )}
              >
                {isDragActive ? (
                  <motion.p
                    initial={reduce ? false : { opacity: 0 }}
                    animate={{ opacity: 1 }}
                    transition={{ duration: reduce ? 0 : 0.2 }}
                    className="flex flex-col items-center text-text/70"
                  >
                    松开以添加文件
                    <Upload className="h-4 w-4 text-accent" aria-hidden="true" />
                  </motion.p>
                ) : (
                  <Upload className="h-4 w-4 text-accent" aria-hidden="true" />
                )}
              </motion.div>
            )}

            {!compact && !files.length && (
              <motion.div
                variants={secondaryVariant}
                className="absolute inset-0 z-30 mx-auto mt-4 flex h-32 w-full max-w-[8rem] items-center justify-center rounded-md border border-dashed border-accent/50 bg-transparent opacity-0"
              ></motion.div>
            )}
          </div>
        </div>
      </motion.div>
    </div>
  );
};

export function GridPattern() {
  const columns = 41;
  const rows = 11;
  return (
    <div className="flex shrink-0 scale-105 flex-wrap items-center justify-center gap-x-px gap-y-px bg-border/20">
      {Array.from({ length: rows }).map((_, row) =>
        Array.from({ length: columns }).map((_, col) => {
          const index = row * columns + col;
          return (
            <div
              key={`${col}-${row}`}
              className={`flex h-10 w-10 shrink-0 rounded-[2px] ${
                index % 2 === 0
                  ? "bg-surface"
                  : "bg-surface shadow-[0px_0px_1px_3px_var(--sop-surface)_inset]"
              }`}
            />
          );
        }),
      )}
    </div>
  );
}
