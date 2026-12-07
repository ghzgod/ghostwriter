import React from "react";
import ReactDOM from "react-dom/client";
import "../App.css";
import "./popover.css";
import TrayPopover from "./TrayPopover";
import { bootChildWebview } from "@/lib/utils/theme";
import "@/i18n";

bootChildWebview();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <TrayPopover />
  </React.StrictMode>,
);
