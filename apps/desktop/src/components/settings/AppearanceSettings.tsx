import { RadioGroup } from "radix-ui";
import { Check, Palette } from "lucide-react";
import { themes, type useAppearance } from "../../hooks/useAppearance";
import { Card } from "../base/ui";

export function AppearanceSettings({ theme: selected, select, persistenceError }: ReturnType<typeof useAppearance>) {
  return <Card title="Appearance" icon={Palette} id="appearance-title">
    <RadioGroup.Root aria-label="Color theme" value={selected} onValueChange={select} className="grid grid-cols-4 gap-2">
      {themes.map(theme => {
        const [name] = theme.name.split(" · ");
        return <RadioGroup.Item key={theme.id} value={theme.id} aria-label={theme.name} title={theme.name}
          className="relative h-auto flex-col items-stretch gap-2 rounded-2xl border-line bg-raised p-2 text-left data-[state=checked]:border-accent">
          <span data-theme={theme.id} className="relative block h-10 overflow-hidden rounded-xl bg-bg">
            <span className="absolute inset-x-2 bottom-2 top-5 rounded-lg bg-surface" />
            <span className="absolute bottom-4 left-4 h-2 w-10 rounded-full bg-accent" />
          </span>
          <span className="px-1 pb-1 text-xs">{name}</span>
          <RadioGroup.Indicator className="absolute right-3 top-3 grid size-5 place-items-center rounded-full bg-accent text-on-accent">
            <Check className="size-3" strokeWidth={3} />
          </RadioGroup.Indicator>
        </RadioGroup.Item>;
      })}
    </RadioGroup.Root>
    {persistenceError && <p role="alert" className="text-sm text-warn">Local appearance storage is unavailable. This window still uses the selected theme. Choose another theme to retry.</p>}
  </Card>;
}
