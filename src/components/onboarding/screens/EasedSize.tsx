import {
  useLayoutEffect,
  useRef,
  useState,
  type FC,
  type ReactNode,
} from "react";

interface Box {
  width: number;
  height: number;
}

/** Narrowest width at which `el` keeps its current height (no extra line). */
const tightWidth = (el: HTMLElement, height: number) => {
  // offsetWidth rounds down, so one more pixel cannot wrap.
  let [low, high] = [0, el.offsetWidth + 1];
  while (high - low > 1) {
    const probe = (low + high) >> 1;
    el.style.width = `${probe}px`;
    const tooNarrow = el.offsetHeight > height;
    [low, high] = tooNarrow ? [probe, high] : [low, probe];
  }
  return high;
};

/** Eases between content sizes; wrapped text is pulled in as far as it can go. */
export const EasedSize: FC<{ children: ReactNode }> = ({ children }) => {
  const inner = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState<Box>();

  useLayoutEffect(() => {
    const el = inner.current;
    if (!el) return;
    const fit = () => {
      el.style.width = "";
      const height = el.offsetHeight;
      const width = tightWidth(el, height);
      el.style.width = `${width}px`;
      setBox((prev) =>
        prev && prev.width === width && prev.height === height
          ? prev
          : { width, height },
      );
    };
    // A pinned width hides shrinking content, so DOM edits remeasure as well.
    const resize = new ResizeObserver(fit);
    const mutate = new MutationObserver(fit);
    resize.observe(el);
    mutate.observe(el, { subtree: true, childList: true, characterData: true });
    fit();
    return () => {
      resize.disconnect();
      mutate.disconnect();
    };
  }, []);

  return (
    <div className="tm-eased" style={box}>
      <div className="tm-eased-inner" ref={inner}>
        {children}
      </div>
    </div>
  );
};
