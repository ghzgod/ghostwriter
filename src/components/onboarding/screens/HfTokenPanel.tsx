import { useEffect, useRef, useState, type FC } from "react";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../ui/Button";
import { HfTokenField, type HfTokenState } from "../../shared/HfTokenField";

const ConnectedLine: FC<{ account: string; onChange: () => void }> = ({
  account,
  onChange,
}) => {
  const { t } = useTranslation();
  return (
    <div className="mb-[14px] flex h-[36px] w-full flex-none items-center gap-[8px] rounded-[8px] bg-group pe-[6px] ps-[12px] text-start text-small shadow-[var(--group-shadow)]">
      <Check
        strokeWidth={2.5}
        aria-hidden="true"
        className="size-[14px] shrink-0 text-pos"
      />
      <span className="min-w-0 flex-1 truncate">
        {t("hfToken.connectedAs", { name: account })}
      </span>
      <Button onClick={onChange} variant="secondary">
        {t("hfToken.change")}
      </Button>
    </div>
  );
};

const ConnectForm: FC<{ hf: HfTokenState }> = ({ hf }) => {
  const { t } = useTranslation();
  return (
    <div className="mb-[12px] flex w-full flex-none flex-col gap-[6px] text-start">
      <h2 className="text-sm font-semibold text-text">
        {t("hfToken.connect")}
      </h2>
      <p className="text-small text-ink-2">{t("hfToken.intro")}</p>
      <HfTokenField variant="block" hf={hf} />
    </div>
  );
};

/**
 * Downloads need a Hugging Face token that passed a test. After it does, a
 * single line says so and "Change" brings the field back.
 */
export const HfTokenPanel: FC<{ hf: HfTokenState }> = ({ hf }) => {
  const [editing, setEditing] = useState(false);
  const lastStatus = useRef(hf.status);

  // Each fresh pass puts the field away again.
  useEffect(() => {
    const justPassed = lastStatus.current !== "ok" && hf.status === "ok";
    lastStatus.current = hf.status;
    if (justPassed) setEditing(false);
  }, [hf.status]);

  const connected = hf.status === "ok" && !editing;
  return connected ? (
    <ConnectedLine account={hf.message} onChange={() => setEditing(true)} />
  ) : (
    <ConnectForm hf={hf} />
  );
};
