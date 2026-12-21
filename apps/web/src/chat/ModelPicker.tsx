import { Brain, ChevronDown, Eye, EyeOff } from "lucide-react";
import { useState } from "react";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuLabel, DropdownMenuRadioGroup,
  DropdownMenuRadioItem, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { InputGroupButton } from "@/components/ui/input-group";
import type { ExtendedModelSpec } from "../lib/chat";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import { usableModels } from "./useChatSettings";

const modelKey = (ref: ModelRef) => JSON.stringify([ref.providerId, ref.model]);

function contextLabel(tokens: number) {
  if (tokens >= 1_000_000) return `${Math.round(tokens / 1_000_000)}M`;
  if (tokens >= 1000) return `${Math.round(tokens / 1000)}K`;
  return String(tokens);
}

export function ModelPicker({ settings, model, disabled, onModel }: {
  settings?: ChatSettings;
  model?: ModelRef;
  disabled: boolean;
  onModel: (model: ModelRef) => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const providers = usableModels(settings);
  const selectedProvider = settings?.providers.find(({ id }) => id === model?.providerId);
  const selectedVision = providers.find(({ id }) => id === model?.providerId)?.models
    .find(({ id }) => id === model?.model)?.vision;
  const label = model ? `${model.model}${selectedProvider ? ` · ${selectedProvider.name}` : ""}` : "未选择";
  const total = providers.reduce((count, provider) => count + provider.models.length, 0);
  const searchable = total >= 5;
  const term = query.trim().toLocaleLowerCase();
  const visible = term
    ? providers.flatMap((provider) => {
        const models = provider.models.filter((spec) =>
          `${spec.id} ${provider.name}`.toLocaleLowerCase().includes(term));
        return models.length ? [{ provider, models }] : [];
      })
    : providers.map((provider) => ({ provider, models: provider.models }));

  return (
    <DropdownMenu open={open} onOpenChange={(next) => { setOpen(next); if (!next) setQuery(""); }}>
      <DropdownMenuTrigger asChild>
        <InputGroupButton aria-label={`模型：${label}${selectedVision ? "，能读图" : ""}`} disabled={disabled}
          title={label} className="h-8 min-w-0 max-w-20 gap-1 px-1 text-xs @min-[21rem]/agent:max-w-28 @min-[28rem]/agent:max-w-44 @min-[34rem]/agent:max-w-72">
          {selectedVision ? <Eye aria-hidden="true" />
            : model && selectedVision === false ? <EyeOff aria-hidden="true" className="text-muted-foreground" /> : null}
          <span className="flex min-w-0 items-center gap-1.5 text-left leading-tight">
            <span className="truncate font-medium">{model?.model ?? "未配置模型"}</span>
            {selectedProvider && <span className="hidden truncate text-xs font-normal text-muted-foreground @min-[28rem]/agent:inline @min-[36rem]/agent:max-w-28">{selectedProvider.name}</span>}
          </span>
          <ChevronDown aria-hidden="true" className="text-muted-foreground" />
        </InputGroupButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" collisionPadding={8} className="max-h-[min(20rem,var(--radix-dropdown-menu-content-available-height))] w-72 min-w-0 max-w-[calc(100dvw-1rem)]">
        {searchable && (
          <div className="px-1 pb-1">
            <Input aria-label="搜索模型" placeholder="搜索模型" value={query} className="h-7 text-xs"
              onChange={(event) => setQuery(event.currentTarget.value)}
              onKeyDown={(event) => { if (event.key !== "Escape") event.stopPropagation(); }} />
          </div>
        )}
        <DropdownMenuRadioGroup value={model ? modelKey(model) : ""}>
          {visible.map(({ provider, models }) => (
            <DropdownMenuGroup key={provider.id} aria-label={provider.name} className="not-first:mt-1 not-first:border-t not-first:pt-1">
              <DropdownMenuLabel className="wrap-anywhere">{provider.name}</DropdownMenuLabel>
              {models.map((spec) => {
                const next = { providerId: provider.id, model: spec.id };
                const extended = spec as ExtendedModelSpec;
                return (
                  <DropdownMenuRadioItem key={spec.id} value={modelKey(next)}
                    aria-label={`${spec.id} · ${provider.name}${spec.vision ? "，能读图" : ""}`}
                    textValue={spec.id} className="min-h-8 wrap-anywhere"
                    onSelect={() => { if (!model || modelKey(model) !== modelKey(next)) onModel(next); }}>
                    <span className="min-w-0 flex-1">{spec.id}</span>
                    {extended.reasoning && <Brain aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
                    {spec.vision && <Eye aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
                    {spec.contextWindow > 0 && (
                      <span className="shrink-0 font-mono text-[10px] text-muted-foreground">{contextLabel(spec.contextWindow)}</span>
                    )}
                  </DropdownMenuRadioItem>
                );
              })}
            </DropdownMenuGroup>
          ))}
          {searchable && visible.length === 0 && (
            <p className="px-2 py-1.5 text-xs text-muted-foreground">无匹配模型</p>
          )}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
