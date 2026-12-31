(() => {
  const panel = document.getElementById("connection");
  panel.innerHTML = `
    <h2>Windows connection</h2>
    <p>Optional timing test. No camera data leaves this device.</p>
    <label for="pair-code">One-time code from Windows</label>
    <input id="pair-code" type="password" inputmode="numeric" maxlength="10" autocomplete="off">
    <button type="button" id="pair">Connect</button>
    <button type="button" id="probe">Test connection</button>
    <p role="status" id="result">No connection tested.</p>`;
  const input = panel.querySelector("input");
  const status = panel.querySelector("#result");
  async function run(pair) {
    const buttons = panel.querySelectorAll("button");
    buttons.forEach((b) => (b.disabled = true));
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 15000);
    const options = {
      signal: controller.signal,
      cache: "no-store",
      redirect: "error",
    };
    try {
      if (pair) {
        if (!/^\d{10}$/.test(input.value)) throw Error("Enter all ten digits.");
        const code = input.value;
        input.value = "";
        const response = await fetch("/pair", {
          ...options,
          method: "POST",
          headers: { "X-Pair-Code": code },
        });
        if (!response.ok)
          throw Error(
            "Code rejected, used or expired. Restart the Windows host for a new code.",
          );
      }
      const samples = [];
      let details;
      for (let i = 0; i < 5; i++) {
        status.textContent = `Testing connection (${i + 1}/5)`;
        const start = performance.now();
        const response = await fetch("/probe", options);
        if (!response.ok)
          throw Error("Connect with a new code to run the test.");
        details = await response.text();
        samples.push(performance.now() - start);
      }
      const median = samples.sort((a, b) => a - b)[2].toFixed(1);
      status.textContent = `${details} Median HTTPS round trip ${median} ms over 5 requests, including connection overhead.`;
    } catch (error) {
      status.textContent =
        error.name === "Error"
          ? error.message
          : "Windows unavailable. Check the adapter, certificate and host.";
    } finally {
      clearTimeout(timer);
      buttons.forEach((b) => (b.disabled = false));
    }
  }
  panel.querySelector("#pair").onclick = () => run(true);
  panel.querySelector("#probe").onclick = () => run(false);
})();
