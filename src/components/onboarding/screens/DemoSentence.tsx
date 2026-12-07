import type { FC, ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import type { Mode, Phrase } from "./useDemoLoop";

const PHRASES: Phrase[] = [0, 1, 2];
const SAME_CELL = "col-start-1 row-start-1";

const Lit: FC<{ lit: boolean; children?: ReactNode }> = ({ lit, children }) => (
  <span className={lit ? "dm-phrase is-on" : "dm-phrase"}>{children}</span>
);

interface WayProps {
  way: Mode;
  shown: boolean;
  phrase: Phrase;
}

const Way: FC<WayProps> = ({ way, shown, phrase }) => {
  const [first, second, third] = PHRASES.map((i) => shown && phrase === i);
  return (
    <span
      aria-hidden={!shown}
      className={`${SAME_CELL} ${shown ? "dm-swap" : "invisible"}`}
    >
      <Trans
        components={[
          <Lit key="a" lit={first} />,
          <Lit key="b" lit={second} />,
          <Lit key="c" lit={third} />,
        ]}
        i18nKey={`onboarding.demo.${way}`}
      />
    </span>
  );
};

/**
 * Both ways' instructions, plus the hint lines, sit in one grid cell so the
 * tallest sets the height and swapping never moves the layout.
 */
export const DemoSentence: FC<{
  mode: Mode;
  phrase: Phrase;
  /** While a new shortcut goes in, this line replaces the sentence. */
  say: string | null;
}> = ({ mode, phrase, say }) => {
  const { t } = useTranslation();
  const hints = [t("onboarding.demo.pressKeys"), t("onboarding.demo.addKey")];
  const ways: Mode[] = ["hold", "tap"];
  return (
    <>
      {hints.map((line) => (
        <span
          aria-hidden="true"
          key={line}
          className={`${SAME_CELL} invisible`}
        >
          {line}
        </span>
      ))}
      {ways.map((way) => (
        <Way key={way} way={way} phrase={phrase} shown={!say && way === mode} />
      ))}
      {say ? (
        <span role="status" className={`${SAME_CELL} font-[650] text-text`}>
          {say}
        </span>
      ) : null}
    </>
  );
};
