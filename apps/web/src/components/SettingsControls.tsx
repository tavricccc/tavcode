import qrcode from "qrcode-generator";
import React, { useMemo } from "react";

const RowLabel = React.createContext<string | undefined>(undefined);

export const Switch: React.FC<{
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}> = ({ checked, onChange, disabled }) => (
  <button
    type="button"
    role="switch"
    aria-label={React.useContext(RowLabel)}
    aria-checked={checked}
    data-slot="switch"
    data-checked={checked ? "true" : "false"}
    disabled={disabled}
    onClick={() => onChange(!checked)}
  >
    <span />
  </button>
);

export const QrCodeSvg: React.FC<{ value: string; size?: number }> = ({ value, size = 148 }) => {
  const svgMarkup = useMemo(() => {
    try {
      const qr = qrcode(0, "M");
      qr.addData(value);
      qr.make();
      const count = qr.getModuleCount();
      const cell = size / count;
      const rects: string[] = [];
      for (let r = 0; r < count; r++) {
        for (let c = 0; c < count; c++) {
          if (qr.isDark(r, c)) {
            rects.push(
              `<rect x="${(c * cell).toFixed(2)}" y="${(r * cell).toFixed(2)}" width="${(cell + 0.1).toFixed(2)}" height="${(cell + 0.1).toFixed(2)}" fill="#0F172A"/>`,
            );
          }
        }
      }
      return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" width="${size}" height="${size}" style="display:block;width:${size}px;height:${size}px;box-sizing:content-box;border-radius:10px;background:#fff;padding:8px;">${rects.join("")}</svg>`;
    } catch {
      return "";
    }
  }, [value, size]);

  if (!svgMarkup) return null;
  return <div dangerouslySetInnerHTML={{ __html: svgMarkup }} />;
};

export const RowField: React.FC<{
  label: string;
  description?: React.ReactNode;
  children: React.ReactNode;
}> = ({ label, description, children }) => (
  <div className="setting-row">
    <div className="min-w-0 pr-4">
      <div className="text-[13px] font-medium" style={{ color: "var(--text)" }}>
        {label}
      </div>
      {description && (
        <div className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
          {description}
        </div>
      )}
    </div>
    <div className="shrink-0"><RowLabel.Provider value={label}>{children}</RowLabel.Provider></div>
  </div>
);
