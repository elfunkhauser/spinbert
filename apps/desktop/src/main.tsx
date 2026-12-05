import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { MobileApp } from "./pages/MobileApp";
import { TrainingScreen } from "./pages/TrainingScreen";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {window.spinbertMobile ? <MobileApp /> : <TrainingScreen />}
  </StrictMode>,
);
