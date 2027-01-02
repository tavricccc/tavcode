import React from "react";

interface Md3eLoaderProps {
  /** Visual diameter in px (default 16) */
  size?: number;
  /** Wrap in MD3 Expressive tonal circular container */
  contained?: boolean;
  /** Optional inline label next to the indicator */
  label?: string;
  /** Extra className */
  className?: string;
}

/**
 * Material Design 3 Expressive LoadingIndicator.
 * Smoothly morphs between expressive geometric shapes (soft burst, clover,
 * cookie, scallop) while rotating on an expressive spring cadence.
 */
export const Md3eLoader: React.FC<Md3eLoaderProps> = ({
  size = 16,
  contained = false,
  label,
  className = "",
}) => {
  const glyph = (
    <span
      className={contained ? "md3e-loader-contained" : "md3e-loader"}
      style={{ "--loader-size": `${size}px` } as React.CSSProperties}
      role={label ? undefined : "status"}
      aria-label={label ? undefined : "載入中"}
    >
      <span className="md3e-loader-shape" aria-hidden="true" />
    </span>
  );

  if (!label) {
    return className ? <span className={`inline-flex items-center ${className}`}>{glyph}</span> : glyph;
  }

  return (
    <span className={`md3e-loader-wrap ${className}`} role="status">
      {glyph}
      <span>{label}</span>
    </span>
  );
};
