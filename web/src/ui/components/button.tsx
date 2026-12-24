import { cva, type VariantProps } from "class-variance-authority";
import { forwardRef, type ButtonHTMLAttributes } from "react";
import { cn } from "../cn";

const button = cva(
  "inline-flex select-none items-center justify-center gap-2 rounded-full font-medium transition-[background,transform,opacity] duration-150 active:scale-[.97] disabled:pointer-events-none disabled:opacity-45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
  {
    variants: {
      variant: {
        primary: "bg-accent text-app hover:opacity-90",
        secondary: "border border-hair hover:bg-raised",
        ghost: "hover:bg-raised",
        /** Cream cloth, for the one thing to do on a screen. */
        mundu: "bg-mundu text-[#2a2118] font-semibold shadow-mundu hover:brightness-95",
        danger: "text-danger hover:bg-danger/10",
      },
      size: { sm: "h-8 px-3 text-[13px]", md: "h-9 px-4", icon: "size-9" },
    },
    defaultVariants: { variant: "secondary", size: "md" },
  },
);

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement>, VariantProps<typeof button> {}
export const Button = forwardRef<HTMLButtonElement, ButtonProps>(({ className, variant, size, type = "button", ...p }, ref) => (
  <button ref={ref} type={type} className={cn(button({ variant, size }), className)} {...p} />
));
Button.displayName = "Button";
