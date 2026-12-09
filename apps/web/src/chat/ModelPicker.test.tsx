import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import { ModelPicker } from "./ModelPicker";

const spec = { id: "same-model", contextWindow: 8192, maxOutputTokens: 1024, vision: false };
const east = { id: "east", name: "华东服务", baseUrl: "https://east.invalid", keySet: true, models: [spec] };
const west = { ...east, id: "west", name: "华西服务", models: [{ ...spec, vision: true }] };
const off = { ...east, id: "off", name: "未配置服务", keySet: false };
const settings: ChatSettings = {
  providers: [east, west, off], subAgents: 2,
  limits: { maxRework: 2, subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2 },
};

afterEach(cleanup);

it("同名模型按服务区分并把选中状态和精确服务一起回显", async () => {
  const change = vi.fn();
  function Picker() {
    const [value, setValue] = useState<ModelRef>({ providerId: east.id, model: spec.id });
    return <ModelPicker settings={settings} model={value} disabled={false} onModel={(next) => { change(next); setValue(next); }} />;
  }
  render(<Picker />);
  const eastTrigger = screen.getByRole("button", { name: "模型：same-model · 华东服务" });
  expect(eastTrigger).toHaveTextContent(east.name);
  fireEvent.keyDown(eastTrigger, { key: "Enter" });
  const eastOption = await screen.findByRole("menuitemradio", { name: "same-model · 华东服务", checked: true });
  expect(screen.queryByRole("group", { name: off.name })).not.toBeInTheDocument();
  fireEvent.click(eastOption);
  expect(change).not.toHaveBeenCalled();

  fireEvent.keyDown(eastTrigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitemradio", { name: "same-model · 华西服务，能读图", checked: false }));
  expect(change).toHaveBeenCalledExactlyOnceWith({ providerId: west.id, model: spec.id });
  const westTrigger = screen.getByRole("button", { name: "模型：same-model · 华西服务，能读图" });
  expect(westTrigger).toHaveTextContent(west.name);
  fireEvent.keyDown(westTrigger, { key: "Enter" });
  expect(await screen.findByRole("menuitemradio", { name: "same-model · 华西服务，能读图", checked: true })).toBeVisible();
});

it("换入设置不擅自选择其他服务的同名模型", async () => {
  const onModel = vi.fn();
  const value = { providerId: east.id, model: spec.id };
  const { rerender } = render(<ModelPicker settings={settings} model={value} disabled={false} onModel={onModel} />);
  rerender(<ModelPicker settings={{ ...settings, providers: [{ ...east, models: [] }, west] }}
    model={value} disabled={false} onModel={onModel} />);
  const trigger = screen.getByRole("button", { name: "模型：same-model · 华东服务" });
  fireEvent.keyDown(trigger, { key: "Enter" });
  expect(await screen.findByRole("menuitemradio", { name: "same-model · 华西服务，能读图", checked: false })).toBeVisible();
  expect(screen.queryByRole("menuitemradio", { checked: true })).not.toBeInTheDocument();
  expect(onModel).not.toHaveBeenCalled();
});
