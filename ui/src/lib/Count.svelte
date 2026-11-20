<script lang="ts">
  // Число докручивается до нового значения (400 мс), без анимаций — сразу.
  import { untrack } from "svelte";
  import { motionOn } from "./appearance.svelte";

  let { value }: { value: number } = $props();
  let shown = $state(0);
  let frame = 0;

  $effect(() => {
    const to = value;
    const from = untrack(() => shown);
    cancelAnimationFrame(frame);
    if (!motionOn() || from === to) {
      shown = to;
      return;
    }
    const start = performance.now();
    const step = (now: number) => {
      const t = Math.min((now - start) / 400, 1);
      shown = Math.round(from + (to - from) * (1 - (1 - t) ** 3));
      if (t < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame);
  });
</script>

<span class="num">{shown.toLocaleString("ru-RU")}</span>
