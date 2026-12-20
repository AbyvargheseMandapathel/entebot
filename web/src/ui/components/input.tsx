import { forwardRef, type InputHTMLAttributes } from "react";
import { cn } from "../cn";

export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(({ className, ...p }, ref) => (
  <input ref={ref} className={cn("h-9 w-full min-w-0 rounded-xl border border-hair bg-inset px-3 text-[13px] placeholder:text-ink3 transition-[border-color,box-shadow] focus:border-accent focus:ring-2 focus:ring-accent/25", className)} {...p} />
));
Input.displayName = "Input";
