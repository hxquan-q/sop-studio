import { ChevronDown, Eye, EyeOff } from "lucide-react";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuLabel, DropdownMenuRadioGroup,
  DropdownMenuRadioItem, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { InputGroupButton } from "@/components/ui/input-group";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import { usableModels } from "./useChatSettings";

const modelKey = (ref: ModelRef) => JSON.stringify([ref.providerId, ref.model]);

export function ModelPicker({ settings, model, disabled, onModel }: {
  settings?: ChatSettings;
  model?: ModelRef;
  disabled: boolean;
  onModel: (model: ModelRef) => void;
}) {
  const providers = usableModels(settings);
  const selectedProvider = settings?.providers.find(({ id }) => id === model?.providerId);
  const selectedVision = providers.find(({ id }) => id === model?.providerId)?.models
    .find(({ id }) => id === model?.model)?.vision;
  const label = model ? `${model.model}${selectedProvider ? ` · ${selectedProvider.name}` : ""}` : "未选择";

  return (
    <DropdownMenu>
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
        <DropdownMenuRadioGroup value={model ? modelKey(model) : ""}>
          {providers.map((provider) => (
            <DropdownMenuGroup key={provider.id} aria-label={provider.name} className="not-first:mt-1 not-first:border-t not-first:pt-1">
              <DropdownMenuLabel className="wrap-anywhere">{provider.name}</DropdownMenuLabel>
              {provider.models.map((spec) => {
                const next = { providerId: provider.id, model: spec.id };
                return (
                  <DropdownMenuRadioItem key={spec.id} value={modelKey(next)}
                    aria-label={`${spec.id} · ${provider.name}${spec.vision ? "，能读图" : ""}`}
                    textValue={spec.id} className="min-h-8 wrap-anywhere"
                    onSelect={() => { if (!model || modelKey(model) !== modelKey(next)) onModel(next); }}>
                    <span className="min-w-0 flex-1">{spec.id}</span>
                    {spec.vision && <Eye aria-hidden="true" className="text-muted-foreground" />}
                  </DropdownMenuRadioItem>
                );
              })}
            </DropdownMenuGroup>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
