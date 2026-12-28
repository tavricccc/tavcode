import { useState } from "react";
import { pendingQuestions } from "../lib/pendingQuestions";
import { appActions, useThreadEvents } from "../store/useAppStore";

export function QuestionPrompt({ threadId }: { threadId: string }) {
  const { events } = useThreadEvents(threadId);
  const prompt = pendingQuestions(events);
  return prompt && <Answers key={prompt.id} threadId={threadId} questions={prompt.questions} />;
}

function Answers({ threadId, questions }: {
  threadId: string;
  questions: NonNullable<ReturnType<typeof pendingQuestions>>["questions"];
}) {
  const [answers, setAnswers] = useState<string[]>([]);
  const [sending, setSending] = useState(false);
  const [hidden, setHidden] = useState(false);
  if (hidden) return null;
  return (
    <div className="question-prompt">
      {questions.map(({ title, options }, i) => (
        <fieldset key={title}>
          <legend>{title}</legend>
          {options.map((option, j) => (
            <button key={j} type="button" aria-pressed={answers[i] === option}
              onClick={() => setAnswers(questions.map((_, k) => i === k ? option : answers[k]))}>
              {option}
            </button>
          ))}
        </fieldset>
      ))}
      <button type="button" onClick={() => setHidden(true)}>自行輸入</button>
      <button type="button" disabled={sending || !questions.every((_, i) => answers[i])}
        onClick={async () => {
          setSending(true);
          const text = answers.map((a, i) => (i + 1) + ". " + a).join("\n");
          if (await appActions.sendMessage(threadId, text, { mode: "steer" })) setHidden(true);
          setSending(false);
        }}>送出回答</button>
    </div>
  );
}
