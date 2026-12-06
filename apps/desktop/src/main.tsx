import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import { ContextMenu } from "./components/ContextMenu";
import "./styles.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
    {/* Octet's own right-click menu, over every screen (the web view's never shows). */}
    <ContextMenu />
  </StrictMode>,
);
