import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import type { AppSettings } from "./app_settings";

export type ResolvedModel = NonNullable<ReturnType<ModelRuntime["getModel"]>>;

export interface StepModelSource {
  model: ResolvedModel;
  runtime: ModelRuntime;
}

export interface ModelOptionDto {
  id: string;
  name: string;
  contextWindow?: number;
}

export interface ProviderModelsDto {
  id: string;
  name: string;
  baseUrl?: string;
  configured: boolean;
  models: ModelOptionDto[];
}

export interface ModelsDto {
  default: { provider: string; model: string } | null;
  providers: ProviderModelsDto[];
  error?: string;
}

export function listModels(runtime: ModelRuntime, settings: AppSettings): ModelsDto {
  const providers = runtime
    .getProviders()
    .map((provider) => ({
      id: provider.id,
      name: provider.name,
      baseUrl: provider.baseUrl,
      configured: runtime.hasConfiguredAuth(provider.id),
      models: runtime.getModels(provider.id).map((model) => ({
        id: model.id,
        name: model.name,
        contextWindow: model.contextWindow,
      })),
    }))
    .filter((provider) => provider.models.length > 0);
  const modelError = runtime.getError();
  return {
    default:
      settings.defaultProvider && settings.defaultModel
        ? { provider: settings.defaultProvider, model: settings.defaultModel }
        : null,
    providers,
    ...(modelError ? { error: modelError } : {}),
  };
}

/// 设置的模型不存在或该 provider 没有认证时返回 undefined，让 Pi 用自己的默认模型。
export function resolveConfiguredModel(
  runtime: ModelRuntime,
  settings: AppSettings,
): StepModelSource | undefined {
  const { defaultProvider, defaultModel } = settings;
  if (!defaultProvider || !defaultModel) return undefined;
  if (!runtime.hasConfiguredAuth(defaultProvider)) return undefined;
  const model = runtime.getModel(defaultProvider, defaultModel);
  return model ? { model, runtime } : undefined;
}
