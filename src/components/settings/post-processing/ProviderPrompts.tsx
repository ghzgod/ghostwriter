import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { Button } from "@/components/ui/Button";
import { Dropdown } from "@/components/ui/Dropdown";
import { Input } from "@/components/ui/Input";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { Textarea } from "@/components/ui/Textarea";
import { useSettings } from "@/hooks/useSettings";
import { notify } from "@/stores/noticeStore";
import { useApply } from "./useApply";

/** Instructions for an online service: saved prompts to pick, edit, add and delete. */
export const ProviderPrompts: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const apply = useApply();
  const prompts = getSetting("post_process_prompts") ?? [];
  const selectedId = getSetting("post_process_selected_prompt_id");
  const current = prompts.find((p) => p.id === selectedId) ?? prompts[0];

  // A new prompt is a draft until saved; with none saved the draft is all there is.
  const [adding, setAdding] = useState(false);
  const [asking, setAsking] = useState(false);
  const [name, setName] = useState(current?.name ?? "");
  const [text, setText] = useState(current?.prompt ?? "");
  const drafting = adding || !current;

  useEffect(() => {
    if (adding) return;
    setName(current?.name ?? "");
    setText(current?.prompt ?? "");
    setAsking(false);
  }, [current?.id, current?.name, current?.prompt, adding]);

  const startNew = () => {
    setAdding(true);
    setName("");
    setText("");
  };

  const save = async () => {
    const label = name.trim();
    if (!label || !text.trim()) return;
    if (drafting) {
      const r = await commands.addPostProcessPrompt(label, text);
      if (r.status === "error") {
        notify({ title: r.error });
        return;
      }
      setAdding(false);
      await apply(commands.setPostProcessSelectedPrompt(r.data.id));
    } else {
      await apply(commands.updatePostProcessPrompt(current.id, label, text));
    }
  };

  const dirty = drafting
    ? name.trim() !== "" && text.trim() !== ""
    : name !== current.name || text !== current.prompt;

  return (
    <SettingsGroup
      title={t("settings.cleanup.prompt.title")}
      actions={
        <Button variant="secondary" onClick={startNew} disabled={adding}>
          {t("settings.cleanup.prompt.new")}
        </Button>
      }
    >
      <SettingContainer
        title={t("settings.cleanup.prompt.saved")}
        description={t("settings.cleanup.prompt.savedDescription")}
        grouped
      >
        <Dropdown
          options={prompts.map((p) => ({ value: p.id, label: p.name }))}
          selectedValue={drafting ? null : current.id}
          placeholder={t("settings.cleanup.prompt.newPlaceholder")}
          onSelect={(id) => {
            setAdding(false);
            void apply(commands.setPostProcessSelectedPrompt(id));
          }}
        />
      </SettingContainer>
      <SettingContainer
        title={t("settings.cleanup.prompt.name")}
        description={t("settings.cleanup.prompt.nameDescription")}
        grouped
        control="free"
      >
        <Input
          className="w-[240px]"
          aria-label={t("settings.cleanup.prompt.name")}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </SettingContainer>
      <div className="flex flex-col gap-2 px-4 py-3">
        <Textarea
          variant="compact"
          className="w-full"
          aria-label={t("settings.cleanup.prompt.text")}
          placeholder={t("settings.cleanup.prompt.textPlaceholder")}
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <p className="text-xs text-text2 text-balance">
          {t("settings.cleanup.prompt.tip")}
        </p>
        <div className="flex items-center justify-end gap-2">
          {asking && !drafting ? (
            <>
              <span className="me-auto text-xs text-text2">
                {t("settings.cleanup.prompt.deleteAsk", { name: current.name })}
              </span>
              <Button variant="secondary" onClick={() => setAsking(false)}>
                {t("settings.models.cancel")}
              </Button>
              <Button
                variant="danger"
                onClick={() => {
                  setAsking(false);
                  void apply(commands.deletePostProcessPrompt(current.id));
                }}
              >
                {t("common.delete")}
              </Button>
            </>
          ) : (
            <>
              {drafting ? (
                prompts.length > 0 && (
                  <Button variant="secondary" onClick={() => setAdding(false)}>
                    {t("settings.models.cancel")}
                  </Button>
                )
              ) : (
                <Button
                  variant="danger-ghost"
                  className="-ms-3 me-auto"
                  onClick={() => setAsking(true)}
                >
                  {t("common.delete")}
                </Button>
              )}
              <Button
                variant="primary"
                disabled={!dirty}
                onClick={() => void save()}
              >
                {t("settings.cleanup.prompt.save")}
              </Button>
            </>
          )}
        </div>
      </div>
    </SettingsGroup>
  );
};
