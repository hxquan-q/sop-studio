import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@raystack/apsara/style-no-fonts.css";
import "./styles.css";
import "./globals.css";
import { App } from "./App";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <TooltipProvider delayDuration={300}>
      <App />
      <Toaster theme="light" position="bottom-right" />
    </TooltipProvider>
  </StrictMode>,
);
