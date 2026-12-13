import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { App } from "./App";
import { keepInvite } from "./lib/invite";
import "./index.css";
import { makeQueryClient } from "./query";

const queryClient = makeQueryClient();

// Made-up data for trying a screen against worst-case values; a build leaves this out.
if (import.meta.env.DEV && new URLSearchParams(location.search).has("data")) await import("./dev/radar-data");

keepInvite();
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <App />
      </BrowserRouter>
    </QueryClientProvider>
  </StrictMode>,
);
