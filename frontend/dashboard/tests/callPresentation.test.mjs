import test from "node:test";
import assert from "node:assert/strict";
import { callSections, modelName, phrases } from "../src/callPresentation.ts";

test("captions preserve numbers and split sentences and long words", () => {
  assert.deepEqual(phrases("You had 4.2% success. 661 calls failed!"), ["You had 4.2% success.", "661 calls failed!"]);
  const word = "🙂".repeat(175);
  assert.equal(phrases(word).join(""), word);
  assert.equal(phrases(word).length, 3);
  assert.deepEqual(phrases(""), []);
});

test("WATI resolves each recipient separately and preserves unknown fields", () => {
  const receivers = ["Amy", "Lee"].map(name => ({customParams:[{name:"name",value:name}]}));
  const sections=callSections({request:{templateBody:"Hello {{ name }} {{1}} {{missing}}",body:{receivers}},response:{result:true}},"wati");
  assert.deepEqual(sections.filter(s=>s.label==="Message preview").map(s=>s.text),["Hello Amy Amy {{missing}}","Hello Lee Lee {{missing}}"]);
  assert.match(sections.at(-1).text,/true/);
});

test("Gemini extracts multipart text, model and outcome", () => {
  const exchange={request:{body:{contents:[{role:"user",parts:[{text:"First"},{text:"Second"}]}]}},response:{candidates:[{content:{parts:[{text:"Answer"}]},finishReason:"STOP"}]}};
  assert.equal(modelName(exchange,"/v1beta/models/gemini-test:generateContent"),"gemini-test");
  assert.deepEqual(callSections(exchange,"gemini").map(s=>s.text),["First\nSecond","Answer","STOP"]);
});

test("Groq messages, choices, errors and missing replies are readable", () => {
  const request={body:{model:"demo",messages:[{role:"user",content:"Hi"}]}};
  assert.deepEqual(callSections({request,response:{choices:[{message:{content:"Hello"}}]}},"groq").map(s=>s.text),["Hi","Hello"]);
  assert.match(callSections({request,response:{error:{message:"Unavailable"}}},"groq").at(-1).text,/Unavailable/);
  assert.deepEqual(callSections({request:{body:null},response:null},"other"),[]);
});
