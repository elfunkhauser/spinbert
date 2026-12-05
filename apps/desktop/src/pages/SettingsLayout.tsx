import { useRef, type ReactNode } from "react";
import { Tabs } from "radix-ui";
import { Activity, Bike, Bluetooth, ChevronLeft, ChevronRight, DatabaseBackup, Gamepad2, Heart, LayoutDashboard, Palette, Share2 } from "lucide-react";

const groups = [
  { name: "Devices", links: [["Trainer", Bike], ["Equipment", Bluetooth], ["Remote", Gamepad2]] },
  { name: "Preferences", links: [["Athlete and zones", Heart], ["Dashboard", LayoutDashboard], ["Appearance", Palette]] },
  { name: "Data", links: [["Strava", Share2], ["Backup", DatabaseBackup], ["Diagnostics", Activity]] },
] as const;
export type SettingsSection = typeof groups[number]["links"][number][0];
const sectionNames = groups.flatMap(group => group.links.map(([label]) => label));

export function SettingsLayout({ phone, sections, section, onSectionChange }: {
  phone: boolean; sections: Record<SettingsSection, ReactNode>;
  section: SettingsSection | null; onSectionChange: (section: SettingsSection | null) => void;
}) {
  const phoneLinks = useRef<Partial<Record<SettingsSection, HTMLButtonElement | null>>>({});

  const categories = groups.map(({ name, links }) => <section key={name} aria-label={name} className="mt-4">
    <h2 className="card-title mb-1">{name}</h2>
    {links.map(([label, Icon]) => phone
      ? <button key={label} className="settings-link" ref={link => { phoneLinks.current[label] = link; }}
          onClick={() => onSectionChange(label)}><Icon size={18} /><span>{label}</span><ChevronRight className="ml-auto text-muted" size={16} /></button>
      : <Tabs.Trigger key={label} value={label} className="settings-category"
          onPointerDown={event => { event.currentTarget.dataset.pointerFocus = ""; }}
          onKeyDown={event => { delete event.currentTarget.dataset.pointerFocus; }}
          onBlur={event => { delete event.currentTarget.dataset.pointerFocus; }}>
          <Icon size={18} />{label}
        </Tabs.Trigger>)}
  </section>);

  if (!phone) return <Tabs.Root value={section ?? "Trainer"} onValueChange={value => {
    const next = sectionNames.find(label => label === value);
    if (next) onSectionChange(next);
  }} orientation="vertical" className="desktop-settings">
    <aside className="card scroll-area sticky top-0">
      <h1 className="numeric text-4xl font-bold">Settings</h1>
      <Tabs.List aria-label="Settings categories">{categories}</Tabs.List>
    </aside>
    {Object.entries(sections).map(([label, content]) =>
      <Tabs.Content key={label} value={label} forceMount={label === "Trainer" || label === "Appearance" ? undefined : true}
        className="settings-detail scroll-area data-[state=inactive]:hidden">{content}</Tabs.Content>)}
  </Tabs.Root>;

  return <div className="phone-settings">
    <div hidden={section !== null} className="card">
      <h1 className="numeric text-4xl font-bold">Settings</h1>
      {categories}
    </div>
    {section && <header className="flex items-center gap-3 border-b border-line px-3 py-1">
      <button type="button" autoFocus className="ghost px-1" onClick={() => {
        onSectionChange(null);
        requestAnimationFrame(() => phoneLinks.current[section]?.focus());
      }}><ChevronLeft size={16} />Settings</button>
      {(section === "Trainer" || section === "Equipment") && <h1 className="font-semibold">{section}</h1>}
    </header>}
    {section && sections[section]}
  </div>;
}
