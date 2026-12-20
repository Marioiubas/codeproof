import type { CSSProperties, ReactNode } from "react";

export type Device = "iphone-15" | "pixel-8" | "macbook-air";

const BEZEL: Record<Device, { radius: number; padding: number }> = {
  "iphone-15": { radius: 48, padding: 14 },
  "pixel-8": { radius: 40, padding: 12 },
  "macbook-air": { radius: 12, padding: 18 },
};

/** Style for the device mockup a screenshot is placed into on the marketing export. */
export function mockupFrameStyle(device: Device): CSSProperties {
  const { radius, padding } = BEZEL[device];
  return { borderRadius: radius, padding, background: "#111", display: "inline-block" };
}

export function MockupFrame({ device, children }: { device: Device; children: ReactNode }) {
  return <div style={mockupFrameStyle(device)}>{children}</div>;
}
