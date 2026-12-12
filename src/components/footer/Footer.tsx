import React from "react";

import UpdateChecker from "../update-checker";
import NoticeChip from "./NoticeChip";
import TranscriptionStatus from "./TranscriptionStatus";

interface FooterProps {
  onShowHistory: () => void;
}

const Footer: React.FC<FooterProps> = ({ onShowHistory }) => {
  return (
    // Hidden while every slot is empty (updates off, no notice, no job), so no
    // bare hairline sits under the page.
    <div
      data-window-footer
      className="hidden w-full border-t border-sep bg-canvas pt-3 has-[[data-footer-slot]:not(:empty)]:block"
    >
      {/* The same column as the groups: the page's own gutter and clamp. */}
      <div className="content-gutter">
        <div className="settings-page flex justify-between items-center text-xs pb-3 text-text2">
          <div data-footer-slot className="flex min-w-0 items-center gap-4">
            <TranscriptionStatus onShowHistory={onShowHistory} />
          </div>

          <div data-footer-slot className="flex items-center gap-3">
            <UpdateChecker />
            <NoticeChip />
          </div>
        </div>
      </div>
    </div>
  );
};

export default Footer;
