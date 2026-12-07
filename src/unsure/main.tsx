import React from "react";
import ReactDOM from "react-dom/client";
import UnsureQuestion from "./UnsureQuestion";
import { bootChildWebview } from "@/lib/utils/theme";
import "@/i18n";

bootChildWebview();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <UnsureQuestion />
  </React.StrictMode>,
);
