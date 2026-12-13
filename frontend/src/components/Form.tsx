import { Eye, EyeOff } from "lucide-react";
import { useState } from "react";
import type { UseFormRegisterReturn } from "react-hook-form";
import { messageOf } from "../lib/notify";

/** A labelled text input for React Hook Form, with its hint or error underneath. */
export function TextField({
  id,
  label,
  error,
  hint,
  field,
  type = "text",
  ...input
}: {
  id: string;
  label: string;
  error?: string;
  hint?: string;
  field: UseFormRegisterReturn;
  type?: "text" | "email" | "password";
  autoComplete: string;
  inputMode?: "numeric";
  maxLength?: number;
  autoFocus?: boolean;
}) {
  const [show, setShow] = useState(false);
  const secret = type === "password";
  return (
    <div>
      <label htmlFor={id} className="label">
        {label}
      </label>
      <div className="relative">
        <input
          id={id}
          type={secret && show ? "text" : type}
          className={`field ${secret ? "pr-12" : ""}`}
          aria-invalid={!!error}
          aria-describedby={error || hint ? `${id}-help` : undefined}
          {...input}
          {...field}
        />
        {secret && (
          <button
            type="button"
            aria-label={show ? "Hide password" : "Show password"}
            onClick={() => setShow(!show)}
            className="absolute top-0 right-0 grid size-11 place-items-center text-muted hover:text-ink"
          >
            {show ? <EyeOff aria-hidden="true" className="size-4" /> : <Eye aria-hidden="true" className="size-4" />}
          </button>
        )}
      </div>
      {(error || hint) && (
        <p id={`${id}-help`} className={`mt-1 text-sm ${error ? "text-danger" : "text-muted"}`}>
          {error ?? hint}
        </p>
      )}
    </div>
  );
}

export function Failure({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
      {messageOf(error)}
    </p>
  );
}
