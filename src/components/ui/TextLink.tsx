import React from "react";

/** An inline action within a sentence: the accent colour, underlined on hover. */
export const TextLink: React.FC<
  React.ButtonHTMLAttributes<HTMLButtonElement>
> = ({ className = "", type = "button", ...props }) => (
  <button
    type={type}
    className={`py-0.5 text-sm text-accent-text cursor-pointer hover:underline hover:underline-offset-2 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${className}`}
    {...props}
  />
);
