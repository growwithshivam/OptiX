/** A hook template with its [changeable parts] marked. */
export function HookTemplate({ text }: { text: string }) {
  return (
    <p className="text-sm">
      {text.split(/(\[[^\]]+\])/).map((part, i) =>
        i % 2 ? (
          <mark key={i} className="rounded bg-wait-bg px-1 text-wait">
            {part.slice(1, -1)}
          </mark>
        ) : (
          part
        ),
      )}
    </p>
  );
}
