"use client";

import { cjk } from "@streamdown/cjk";
import { Streamdown } from "streamdown";
import type { ComponentProps, HTMLAttributes } from "react";
import { cn } from "../../lib/utils";

export type MessageProps = HTMLAttributes<HTMLDivElement> & {
  from: "assistant" | "user" | "system";
};

export function Message({ className, from, ...props }: MessageProps) {
  return (
    <div
      className={cn(
        "group flex w-full max-w-[95%] flex-col gap-2",
        from === "user" ? "is-user ml-auto items-end" : "is-assistant",
        className,
      )}
      data-message-from={from}
      {...props}
    />
  );
}

export type MessageContentProps = HTMLAttributes<HTMLDivElement>;

export function MessageContent({ className, ...props }: MessageContentProps) {
  return <div className={cn("flex min-w-0 max-w-full flex-col gap-2", className)} {...props} />;
}

export type MessageResponseProps = ComponentProps<typeof Streamdown>;

export function MessageResponse({ className, ...props }: MessageResponseProps) {
  return (
    <Streamdown
      className={cn("size-full [&>*:first-child]:mt-0 [&>*:last-child]:mb-0", className)}
      plugins={{ cjk }}
      {...props}
    />
  );
}
