import * as S from "@radix-ui/react-switch";

export const Switch = ({ checked, onChange, label }: { checked: boolean; onChange: (on: boolean) => void; label: string }) => (
  <S.Root checked={checked} onCheckedChange={onChange} aria-label={label}
    className="relative h-6 w-10 flex-none rounded-full bg-ink/15 outline-none transition-colors focus-visible:ring-2 focus-visible:ring-gold/50 data-[state=checked]:bg-gold">
    <S.Thumb className="block size-5 translate-x-0.5 rounded-full bg-white shadow transition-transform duration-150 data-[state=checked]:translate-x-[18px]" />
  </S.Root>
);
