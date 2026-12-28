import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";

import Controls from "./pages/Controls";
import DisplayPicker from "./pages/DisplayPicker";
import Drawing from "./pages/Drawing";
import Editor from "./pages/Editor";
import Prompter from "./pages/Prompter";
import Projects from "./pages/Projects";
import Recorder from "./pages/Recorder";
import Settings from "./pages/Settings";

/** The Rust side says what a window shows through its address. */
function Page() {
  const params = new URLSearchParams(window.location.search);
  const picker = params.get("picker");
  if (picker !== null) return <DisplayPicker index={Number(picker)} />;
  if (params.has("controls")) return <Controls />;
  if (params.has("drawing")) return <Drawing />;
  if (params.has("prompter")) return <Prompter />;
  if (params.has("projects")) return <Projects />;
  if (params.has("editor")) return <Editor sessionId={params.get("session") ?? ""} />;
  return (
    <Routes>
      <Route path="/recorder" element={<Recorder />} />
      <Route path="/settings" element={<Settings />} />
      <Route path="*" element={<Navigate to="/recorder" replace />} />
    </Routes>
  );
}

export default function App() {
  return (
    <BrowserRouter>
      <Page />
    </BrowserRouter>
  );
}
