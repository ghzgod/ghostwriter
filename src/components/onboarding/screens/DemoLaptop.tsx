import {
  useLayoutEffect,
  useRef,
  useState,
  type FC,
  type RefObject,
} from "react";
import { useTranslation } from "react-i18next";
import type { OSType } from "@/lib/utils/keyboard";
import { cjkSubsetFont } from "@/lib/utils/cjkFont";
import { Keycaps } from "../../shared/Keycaps";
import { DesktopBar } from "../DesktopBar";
import { WindowBar } from "../WindowBar";
import { DemoPill } from "./DemoPill";
import type { DemoScene } from "./useDemoLoop";
import "./demo.css";

interface Props {
  scene: DemoScene;
  os: OSType;
  shortcut: string;
  still: boolean;
  dimmed: boolean;
}

const BAR_STATE = {
  hidden: "idle",
  rec: "recording",
  work: "transcribing",
} as const;

/** Where the drawn pointer sits, in the screen's own pixels. */
const usePointerSpot = (
  screen: RefObject<HTMLDivElement | null>,
  field: RefObject<HTMLDivElement | null>,
  place: DemoScene["pointer"],
  settled: boolean,
  deps: unknown[],
) => {
  const [spot, setSpot] = useState({ x: 0, y: 0 });
  useLayoutEffect(() => {
    const el = screen.current;
    const box = field.current?.getBoundingClientRect();
    const origin = el?.getBoundingClientRect();
    if (!el || !box || !origin || place === "gone") return;
    if (place === "rest") {
      setSpot({ x: el.offsetWidth * 0.8, y: el.offsetHeight * 0.86 });
      return;
    }
    setSpot({
      x: settled
        ? box.right - origin.left - 22
        : box.left - origin.left + Math.min(58, box.width * 0.3),
      y: box.top - origin.top + box.height / 2,
    });
  }, [place, settled, ...deps]);
  return spot;
};

const CursorArrow: FC = () => (
  <svg width="14" height="20" viewBox="0 0 11 16" aria-hidden="true">
    <path
      d="M1 1v12.2l3-2.9 1.9 4.5 2-.9-1.9-4.4h4.1z"
      fill="#111"
      stroke="#fff"
      strokeWidth="1.1"
      strokeLinejoin="round"
    />
  </svg>
);

/** A drawn laptop whose screen plays the hold and tap chapters. */
export const DemoLaptop: FC<Props> = ({
  scene,
  os,
  shortcut,
  still,
  dimmed,
}) => {
  const { t } = useTranslation();
  const screenRef = useRef<HTMLDivElement>(null);
  const fieldRef = useRef<HTMLDivElement>(null);
  // Linux keeps the pointer parked: WebKitGTK renders the glide unevenly.
  const settled = os === "linux";
  const place = settled ? "field" : scene.pointer;
  const spot = usePointerSpot(screenRef, fieldRef, place, settled, [
    scene.chapter,
    os,
  ]);
  const hold = scene.chapter === "hold";
  const { typed } = scene;

  return (
    <div
      className="demo-laptop"
      role="img"
      aria-label={t("onboarding.demo.screenLabel")}
    >
      <div className="dm-lid">
        <span className="dm-cam" />
        <div
          ref={screenRef}
          className={`demo-screen ${dimmed ? "is-dimmed" : ""}`}
        >
          <DesktopBar os={os} size="demo" state={BAR_STATE[scene.pill]} />
          <div
            className="demo-app"
            data-mode={scene.chapter}
            data-focused={scene.focused || undefined}
          >
            <WindowBar
              size="sm"
              title={t(
                hold
                  ? "onboarding.demo.apps.messages"
                  : "onboarding.demo.apps.notes",
              )}
            />
            <div className="dm-body">
              {hold ? (
                <p className="dm-them">{t("onboarding.demo.chat")}</p>
              ) : (
                <p className="dm-note-title">
                  {t("onboarding.demo.noteTitle")}
                </p>
              )}
              <div ref={fieldRef} className="dm-field">
                <span
                  key={typed.key}
                  dir="auto"
                  lang={typed.lang}
                  className={`${typed.landed ? "dm-landed" : ""} ${cjkSubsetFont(typed.value) ?? ""}`}
                >
                  {typed.value}
                </span>
                <span className="dm-caret ms-[1px] inline-block h-[1.1em] w-[1.5px] bg-text align-[-0.18em]" />
              </div>
            </div>
          </div>
          <div className="dm-pill-slot">
            <DemoPill state={scene.pill} still={still} />
          </div>
          <div className="dm-keys">
            <Keycaps
              binding={shortcut}
              osType={os}
              size="screen"
              pressed={scene.keyDown}
            />
          </div>
          <span
            className="dm-pointer"
            data-p={place}
            data-settled={settled || undefined}
            style={{ transform: `translate(${spot.x}px, ${spot.y}px)` }}
          >
            {scene.clicks > 0 && <i key={scene.clicks} className="dm-click" />}
            <CursorArrow />
          </span>
        </div>
      </div>
      <div className="dm-base">
        <span className="dm-notch" />
      </div>
      <div className="dm-floor" />
    </div>
  );
};
