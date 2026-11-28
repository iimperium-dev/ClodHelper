import { MotionConfig } from "framer-motion";
import { StatusProvider } from "./lib/status";
import { TrayPopup } from "./pages/TrayPopup";

/** Окно трей-попапа (?view=tray): свой статус и только попап. */
export function TrayRoot() {
  return (
    <MotionConfig reducedMotion="user">
      <StatusProvider>
        <TrayPopup />
      </StatusProvider>
    </MotionConfig>
  );
}
