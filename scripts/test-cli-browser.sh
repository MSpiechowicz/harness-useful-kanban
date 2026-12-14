#!/bin/sh
# Exercise the installed tools offline, with the same restrictions as runner jobs.
set -eu

for cli in codex claude; do
    image="harness-useful-cli-$cli:latest"
    echo "Testing $image"
    "${DOCKER:-docker}" run --rm --init --network=none --cap-drop=ALL \
        --security-opt=no-new-privileges --user=12345:12345 \
        --tmpfs /home/agent:uid=12345,gid=12345 --workdir /tmp -i "$image" sh -eu <<'CHECK'
bun --version
playwright --version
chromium --version
firefox --version
node --input-type=module <<'JS'
import { chromium, firefox } from 'playwright';
import assert from 'node:assert/strict';

for (const engine of [chromium, firefox]) {
    const browser = await engine.launch();
    try {
        const page = await browser.newPage();
        await page.setContent('<label><input type="checkbox">Enabled</label>');
        const box = page.getByRole('checkbox', { name: 'Enabled' });
        await box.check({ timeout: 5000 });
        assert(await box.isChecked());
        assert((await page.screenshot()).length > 0);
        console.log(`Headless ${engine.name()} passed`, browser.version());
    } finally {
        await browser.close();
    }
}
JS
CHECK
done
