import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { initI18n } from '../../i18n';
import * as api from '../../api';
import { useOperatorView } from '../../lib/useView';
import type { MatCommand, OperatorView } from '../../lib/view';
import EquipmentScreen from '../../equipment/EquipmentScreen';
import type { EquipmentStatus } from '../../equipment/equipment';
import { OperatorPanels } from '../OperatorScreen';
import { Dialog } from '../Dialog';
import confirm from '../../fixtures/operator-confirm.json';
import scored from '../../fixtures/operator-scored.json';
import team from '../../fixtures/operator-team.json';

vi.mock('../../api', async (original) => ({
  ...await original<typeof import('../../api')>(),
  logUiError: vi.fn(), onOperatorView: vi.fn(), getOperatorView: vi.fn(),
  getEquipmentStatus: vi.fn(), finishEquipmentCheck: vi.fn(), setEquipmentPicture: vi.fn(),
}));
const view = confirm as unknown as OperatorView;
const status: EquipmentStatus = { link: 'Searching', driverMissing: false, sound: true,
  monitors: [], boardOn: 'DISPLAY2', boardMonitor: null, previewOn: false, portOverride: null,
  ports: [], activeJudges: [], testPicture: false, simulationAllowed: true };
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(r => { resolve = r; });
  return { promise, resolve };
}
function Feed() {
  const { view, error } = useOperatorView();
  return <p>{view ? 'connected' : error ? 'failed' : 'loading'}</p>;
}
beforeAll(async () => { await initI18n('en'); });
beforeEach(() => { vi.resetAllMocks(); vi.spyOn(console, 'error').mockImplementation(() => {}); });
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

test('regression: Enter on navigation must not confirm a result', async () => {
  const send = vi.fn().mockResolvedValue(undefined);
  render(<OperatorPanels view={view} send={send} footer={<a href="#/secretary">Secretary</a>} />);
  const link = screen.getByRole('link', { name: 'Secretary' });
  link.focus();
  await act(async () => { fireEvent.keyDown(link, { key: 'Enter' }); });
  expect(send).not.toHaveBeenCalled();
});

test('audit: activating the primary action sends exactly one confirmation', async () => {
  const send = vi.fn().mockResolvedValue(undefined);
  render(<OperatorPanels view={view} send={send} />);
  const button = screen.getByTestId('primary-action');
  button.focus();
  await act(async () => { fireEvent.click(button); });
  expect(send).toHaveBeenCalledTimes(1);
  expect(send.mock.calls[0][0]).toHaveProperty('ConfirmResult');
});

function openPoints(send: (command: MatCommand) => Promise<void>) {
  const next = { ...scored, selectedDivision: { ...scored.selectedDivision, scored: {
    ...scored.selectedDivision.scored, rounds: [{ roundNo: 1, contestedPlace: null,
      strikeLabels: [{ number: 1, name: null }], entries: [{ entrant: 801, name: 'Competitor', withdrawn: false, strikes: [null] }] }],
  } } };
  render(<OperatorPanels view={next as unknown as OperatorView} send={send} />);
  fireEvent.click(screen.getByRole('button', { name: 'Competitor, strike 1' }));
  fireEvent.change(screen.getByLabelText('Points'), { target: { value: '12' } });
}
test('regression: rejected score save must retain entered points for retry', async () => {
  const send = vi.fn().mockRejectedValue({ kind: 'Store', message: 'disk unavailable' });
  openPoints(send);
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Save points' })); });
  expect(send).toHaveBeenCalledTimes(1);
  expect(screen.getByLabelText('Points')).toHaveValue('12');
});
test('audit: successful score save closes editor and sends exact points', async () => {
  const send = vi.fn().mockResolvedValue(undefined);
  openPoints(send);
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Save points' })); });
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(send.mock.calls[0][0].SetStrike.result).toEqual({ Points: 12 });
});
test('regression: transient subscription failure must recover without leaving the screen', async () => {
  vi.useFakeTimers();
  vi.mocked(api.onOperatorView).mockRejectedValueOnce(new Error('temporary')).mockResolvedValue(() => {});
  vi.mocked(api.getOperatorView).mockResolvedValue(view);
  render(<Feed />);
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(screen.getByText('connected')).toBeInTheDocument();
});
test('audit: transient snapshot failure retries after successful subscription', async () => {
  vi.useFakeTimers();
  vi.mocked(api.onOperatorView).mockResolvedValue(() => {});
  vi.mocked(api.getOperatorView).mockRejectedValueOnce(new Error('temporary')).mockResolvedValue(view);
  render(<Feed />);
  await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
  expect(screen.getByText('connected')).toBeInTheDocument();
  expect(api.getOperatorView).toHaveBeenCalledTimes(2);
});
test('regression: old equipment cleanup must not finish a newly opened check', async () => {
  const pending = deferred<EquipmentStatus>();
  vi.mocked(api.getEquipmentStatus).mockReturnValueOnce(pending.promise).mockResolvedValue(status);
  vi.mocked(api.setEquipmentPicture).mockResolvedValue(undefined);
  vi.mocked(api.finishEquipmentCheck).mockResolvedValue(undefined);
  const old = render(<EquipmentScreen />);
  await act(async () => {});
  old.unmount();
  render(<EquipmentScreen />);
  await act(async () => {});
  // Start a new check before the old request returns.
  const buttons = screen.getAllByRole('button');
  const picture = buttons.find(b => /picture/i.test(b.textContent ?? ''))!;
  expect(picture).toBeDefined();
  await act(async () => { fireEvent.click(picture); });
  expect(api.setEquipmentPicture).toHaveBeenCalledWith(true);
  await act(async () => { pending.resolve(status); });
  expect(api.finishEquipmentCheck).not.toHaveBeenCalled();
});
test('audit: normal equipment exit releases the finished check once', async () => {
  vi.mocked(api.getEquipmentStatus).mockResolvedValue(status);
  vi.mocked(api.finishEquipmentCheck).mockResolvedValue(undefined);
  const current = render(<EquipmentScreen />);
  await act(async () => {});
  current.unmount();
  await act(async () => {});
  expect(api.finishEquipmentCheck).toHaveBeenCalledTimes(1);
});

test('regression: rejected team setup retains chosen side for retry', async () => {
  const send = vi.fn().mockRejectedValue({ kind: 'Store', message: 'disk unavailable' });
  render(<OperatorPanels view={{ ...team, bout: { ...team.bout, onBoard: false },
    teamMatch: { ...team.teamMatch, started: false } } as unknown as OperatorView} send={send} />);
  fireEvent.click(screen.getByRole('button', { name: /setup|set up/i }));
  const selection = screen.getAllByRole('combobox')[0];
  fireEvent.change(selection, { target: { value: 'Red' } });
  const save = screen.getByRole('dialog').querySelector('button[type="submit"]')!;
  await act(async () => { fireEvent.click(save); });
  expect(send).toHaveBeenCalledTimes(1);
  expect(selection).toBeInTheDocument();
  expect(selection).toHaveValue('Red');
});

test('regression: unmount cancels subscription recovery timer', async () => {
  vi.useFakeTimers();
  vi.mocked(api.onOperatorView).mockRejectedValue(new Error('temporary'));
  const mounted = render(<Feed />);
  await act(async () => {});
  mounted.unmount();
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(api.onOperatorView).toHaveBeenCalledTimes(1);
});

test('regression: modal includes textarea and links in focus order and restores outside content', () => {
  const background = document.createElement('button');
  document.body.append(background);
  background.focus();
  const modal = render(<Dialog title="Audit dialog" onClose={() => {}} actions={[{ label: 'Close', onClick: () => {} }]}>
    <textarea aria-label="Notes" /><a href="#help">Help</a>
  </Dialog>);
  expect(background).toHaveAttribute('inert');
  fireEvent.keyDown(window, { key: 'Tab' });
  expect(screen.getByLabelText('Notes')).toHaveFocus();
  fireEvent.keyDown(window, { key: 'Tab' });
  expect(screen.getByRole('link', { name: 'Help' })).toHaveFocus();
  modal.unmount();
  expect(background).not.toHaveAttribute('inert');
  expect(background).toHaveFocus();
  background.remove();
});

test('UX-01: focusing a control behind sticky .op-clock-controls scrolls .op-right up to uncover it', () => {
  const { container } = render(
    <OperatorPanels view={view} send={vi.fn()} />,
  );
  const pane = container.querySelector<HTMLElement>('.op-right')!;
  expect(pane).toBeTruthy();
  const sticky = document.createElement('div');
  sticky.className = 'op-clock-controls';
  pane.prepend(sticky);
  const target = pane.querySelector<HTMLElement>('button')!;
  expect(target).toBeTruthy();

  pane.scrollTop = 200;
  pane.getBoundingClientRect = () => ({ top: 100, bottom: 500, left: 0, right: 380, width: 380, height: 400, x: 0, y: 100, toJSON: () => ({}) });
  sticky.getBoundingClientRect = () => ({ top: 100, bottom: 160, left: 0, right: 380, width: 380, height: 60, x: 0, y: 100, toJSON: () => ({}) });
  target.getBoundingClientRect = () => ({ top: 120, bottom: 156, left: 0, right: 160, width: 160, height: 36, x: 0, y: 120, toJSON: () => ({}) });

  fireEvent.focus(target);
  // topEdge = 160 + 4 = 164; target.top = 120 -> delta = 44 -> scrollTop = 200 - 44 = 156.
  expect(pane.scrollTop).toBe(156);
});
