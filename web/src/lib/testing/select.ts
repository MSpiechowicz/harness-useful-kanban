import { fireEvent, screen } from '@testing-library/svelte';

/**
 * Picks an option of the custom Select the way a user would: opens the combobox named `name`, clicks the option
 * named `option`. Both match the accessible name, exactly for a string. Resolves once the choice is made.
 */
export async function chooseOption(name: string | RegExp, option: string | RegExp): Promise<void> {
  await fireEvent.click(screen.getByRole('combobox', { name }));
  await fireEvent.click(await screen.findByRole('option', { name: option }));
}
