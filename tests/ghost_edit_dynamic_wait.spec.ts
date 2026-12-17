import { test, expect, rowInfo } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

test("Dynamic Wait renders under the time limit and saves", async ({
  page,
}) => {
  await installTauriMock(page, {
    settings: { post_process_enabled: true, cleanup_runs_on: "built_in" },
    commands: {
      change_cleanup_dynamic_wait_setting: { status: "ok", data: null },
    },
  });
  await page.goto("/");
  await page.locator('p[title="Proofreading"]').click();

  const row = page.getByText("Dynamic Wait", { exact: true });
  await expect(row).toBeVisible();
  await expect(await rowInfo(page, "Dynamic Wait")).toContainText(
    "Allows up to twice the Maximum Wait while the CPU is busy",
  );
  // It sits directly under Maximum Wait.
  const [wait, dyn] = await Promise.all([
    page.getByText("Maximum Wait", { exact: true }).boundingBox(),
    row.boundingBox(),
  ]);
  expect(dyn!.y).toBeGreaterThan(wait!.y);

  const toggle = page.getByRole("checkbox", { name: "Dynamic Wait" });
  await expect(toggle).toBeChecked();
  await toggle.click({ force: true });
  const calls = (await tauriCalls(page)).filter(
    (c) => c.cmd === "change_cleanup_dynamic_wait_setting",
  );
  expect(calls).toEqual([
    { cmd: "change_cleanup_dynamic_wait_setting", args: { enabled: false } },
  ]);
});
