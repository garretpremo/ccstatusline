// Preloaded into the legacy node process by the parity harness so that both
// implementations render the same instant on the same machine state.
//   FAKE_NOW_MS                    pins Date.now() and argument-less `new Date()`
//   FAKE_MEM_TOTAL / FAKE_MEM_FREE pin os.totalmem() / os.freemem() (bytes)
const fixed = Number(process.env.FAKE_NOW_MS);
if (process.env.FAKE_NOW_MS && Number.isFinite(fixed)) {
    const RealDate = Date;
    class FakeDate extends RealDate {
        constructor(...args) {
            if (args.length === 0) {
                super(fixed);
            } else {
                super(...args);
            }
        }
        static now() {
            return fixed;
        }
    }
    globalThis.Date = FakeDate;
}
if (process.env.FAKE_MEM_TOTAL && process.env.FAKE_MEM_FREE) {
    const os = require('node:os');
    const total = Number(process.env.FAKE_MEM_TOTAL);
    const free = Number(process.env.FAKE_MEM_FREE);
    os.totalmem = () => total;
    os.freemem = () => free;
    require('node:module').syncBuiltinESMExports();
}
