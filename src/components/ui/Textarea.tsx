import React from "react";

interface TextareaProps
  extends React.TextareaHTMLAttributes<HTMLTextAreaElement> {
  variant?: "default" | "compact";
}

export const Textarea: React.FC<TextareaProps> = ({
  className = "",
  variant = "default",
  ...props
}) => {
  const baseClasses =
    "px-2 py-1 text-sm bg-[var(--field)] border-[0.5px] border-[var(--field-border)] shadow-[var(--field-shadow)] text-text rounded-[5px] text-start placeholder:text-text2 transition-colors duration-150 focus:outline-hidden focus:border-accent focus:ring-2 focus:ring-[color-mix(in_srgb,var(--accent)_30%,transparent)] resize-none";

  const variantClasses = {
    default: "min-h-[100px]",
    compact: "min-h-[80px]",
  };

  return (
    <textarea
      className={`${baseClasses} ${variantClasses[variant]} ${className}`}
      {...props}
    />
  );
};
