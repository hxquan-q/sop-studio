// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Confirmation } from "./confirmation";

afterEach(cleanup);

describe("Confirmation", () => {
  it("disables both proposal actions while a request is in flight", async () => {
    let finish!: () => void;
    const request = new Promise<void>((resolve) => {
      finish = resolve;
    });
    render(
      <Confirmation
        part={{
          kind: "approval",
          id: "proposal-1",
          action: "revise_instructions",
          op_code: "A06",
          summary: "Revise operation",
          payload: { instructions_text: "Updated" },
          state: "pending",
        }}
        onAccept={() => request}
        onReject={vi.fn()}
      />,
    );

    const accept = screen.getByRole("button", { name: "采纳" });
    const reject = screen.getByRole("button", { name: "拒绝" });
    fireEvent.click(accept);

    expect((accept as HTMLButtonElement).disabled).toBe(true);
    expect((reject as HTMLButtonElement).disabled).toBe(true);
    await act(async () => finish());
    expect((accept as HTMLButtonElement).disabled).toBe(false);
    expect((reject as HTMLButtonElement).disabled).toBe(false);
  });
});
