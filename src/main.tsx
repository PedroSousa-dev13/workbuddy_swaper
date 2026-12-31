import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./index.css";
import { App } from "./App";
import { QuickSwitcher } from "./components/QuickSwitcher";

/**
 * A janela "quick" é uma janela Tauri própria (label "quick"). O label é a
 * fonte de verdade; o parâmetro ?window=quick fica como compatibilidade.
 */
function detectQuickWindow(): boolean {
  try {
    if (getCurrentWindow().label === "quick") return true;
  } catch {
    // Fora do runtime Tauri (ex.: pré-visualização no browser): usar o URL.
  }
  return new URLSearchParams(window.location.search).get("window") === "quick";
}

const isQuickWindow = detectQuickWindow();

if (isQuickWindow) {
  document.body.dataset.window = "quick";
}

const container = document.getElementById("root");
if (!container) {
  throw new Error("Elemento #root não encontrado em index.html.");
}

createRoot(container).render(
  <StrictMode>{isQuickWindow ? <QuickSwitcher /> : <App />}</StrictMode>,
);
