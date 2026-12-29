import React, { useRef } from "react";
import { TransformComponent, TransformWrapper, type ReactZoomPanPinchContentRef } from "react-zoom-pan-pinch";

export type ImageControls = ReactZoomPanPinchContentRef;

export function ZoomImage({ src, alt, controls, onZoom, onError }: {
  src: string;
  alt: string;
  controls: React.RefObject<ImageControls | null>;
  onZoom: (expanded: boolean) => void;
  onError: () => void;
}) {
  const expanded = useRef(false);
  return (
    <TransformWrapper
      key={src}
      ref={controls}
      maxScale={12}
      disablePadding
      doubleClick={{ mode: "toggle", step: 0.8 }}
      wheel={{ step: 0.15 }}
      onTransformed={(_, { scale }) => {
        const next = scale > 1.001;
        if (next === expanded.current) return;
        expanded.current = next;
        onZoom(next);
      }}
    >
      <TransformComponent
        wrapperClass="zoom-viewport"
        wrapperStyle={{ width: "100%", height: "100%", touchAction: "none" }}
        contentStyle={{ width: "100%", height: "100%" }}
      >
        <img src={src} alt={alt} draggable={false} onError={onError}
          style={{ width: "100%", height: "100%", maxWidth: "none", maxHeight: "none", objectFit: "contain" }} />
      </TransformComponent>
    </TransformWrapper>
  );
}
