import { memo, useEffect, useRef } from "react";
import { type Avatar, mascot } from "../../mascot";

/** The mascot SVG, drawn by mascot.ts, placed in a React tree. */
export const Face = memo(function Face({ avatar, size, working = false }: { avatar: Avatar; size: number; working?: boolean }) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => { ref.current?.replaceChildren(mascot(avatar, size, { working })); }, [avatar.shape, avatar.color, avatar.expression, avatar.person, size, working]);
  return <span ref={ref} className="inline-flex flex-none" style={{ width: size, height: size }} />;
});
