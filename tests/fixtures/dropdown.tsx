// Cases the app has no single screen for: disabled and repeated values, a
// long list, and a list in a dialog. Served by the dev server only.
import React, { useState } from "react";
import ReactDOM from "react-dom/client";
import "../../src/App.css";
import "../../src/i18n";
import { Dialog } from "../../src/components/ui/Dialog";
import {
  Dropdown,
  type DropdownOption,
} from "../../src/components/ui/Dropdown";
import { SettingContainer } from "../../src/components/ui/SettingContainer";

if (new URLSearchParams(location.search).get("dir") === "rtl")
  document.documentElement.dir = "rtl";

const RETENTION = [
  { value: "last_5", label: "Last 5" },
  { value: "forever", label: "Forever" },
];

const FRUIT: DropdownOption[] = [
  "Apple",
  "Apricot",
  "Banana",
  "Blueberry",
  "Cherry",
  ...Array.from({ length: 40 }, (_, i) => `Item ${i + 1}`),
  "Quince",
].map((name) => ({
  value: name,
  label: name,
  disabled: name === "Apple" || name === "Banana" || name === "Quince",
}));

const Row: React.FC<{
  title: string;
  options: DropdownOption[];
  initial: string;
  onCommit: () => void;
}> = ({ title, options, initial, onCommit }) => {
  const [value, setValue] = useState(initial);
  return (
    <SettingContainer title={title} description="Invented setting">
      <Dropdown
        options={options}
        selectedValue={value}
        onSelect={(next) => {
          setValue(next);
          onCommit();
        }}
      />
    </SettingContainer>
  );
};

const Fixture = () => {
  const [open, setOpen] = useState(false);
  const [commits, setCommits] = useState(0);
  const commit = () => setCommits((n) => n + 1);
  return (
    <main className="flex w-[520px] flex-col gap-2 p-4">
      <Row
        title="Keep Notes"
        options={RETENTION}
        initial="last_5"
        onCommit={commit}
      />
      <Row
        title="Keep Clips"
        options={RETENTION}
        initial="last_5"
        onCommit={commit}
      />
      <Row title="Fruit" options={FRUIT} initial="Cherry" onCommit={commit} />
      <button type="button" onClick={() => setOpen(true)}>
        Open Dialog
      </button>
      <output data-testid="commits">{commits}</output>
      <Dialog
        open={open}
        title="Invented Dialog"
        closeLabel="Close"
        onOpenChange={setOpen}
      >
        <Row
          title="Keep Drafts"
          options={RETENTION}
          initial="last_5"
          onCommit={commit}
        />
      </Dialog>
    </main>
  );
};

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <Fixture />,
);
