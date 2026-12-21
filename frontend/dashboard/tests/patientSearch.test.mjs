import assert from "node:assert/strict";
import test from "node:test";
import { documentLookup, checkDocuments } from "../src/patientSearch.ts";

const unexpected = () => { throw Error("Unexpected data source"); };
const check = (lookup, files = [], requests = unexpected) =>
  checkDocuments(lookup, "org", "csrf", files, () => {}, () => {}, requests);

test("follow-up questions never leave the private search flow", async () => {
  const start = documentLookup("Check patient data", undefined, false);
  assert.equal(start.query.op, "clarify");
  assert.match((await check(start)).summary, /patient name/);
  const name = documentLookup('name "Sam Example"', start.query, false);
  assert.equal(name.query.term, "sam example");
  assert.equal(name.label, "Search by patient name");
  const unknown = documentLookup("other confidential details", name.query, false);
  assert.equal(unknown.query.op, "clarify");
  assert.equal(unknown.label, "Patient search");
  assert.equal(documentLookup("Show failed calls", undefined, false), undefined);
});

test("empty archive checks sent requests for an identifier with no sensitive chat text", async t => {
  t.mock.method(global, "fetch", async (url, init) => {
    assert.equal(url,"/api/v1/organizations/org/wati/documents");
    assert.equal(init.headers["X-CSRF-Token"], "csrf");
    assert.equal(init.cache,"no-store");
    assert.equal(init.redirect,"error");
    assert.equal(JSON.parse(init.body).term,"IP456789");
    return Response.json({checked:0, incomplete:0, items:[]});
  });
  const lookup = documentLookup("IP456789 yesterday", undefined, false);
  let requests = 0;
  const result = await check(lookup, [], async (org,filters) => {
    requests++;
    assert.equal(org, "org");
    assert.equal(filters.watiChannel, "sent");
    assert.equal(filters.range.from, new Date(lookup.query.since).toISOString());
    return {ok:true, data:[
      {id:"target",createdAt:filters.range.from,providerSlug:"wati",exchange:{request:{body:{ip:456789}}}},
      {id:"absent",createdAt:filters.range.from,providerSlug:"wati"},
    ]};
  });
  assert.equal(requests, 1);
  assert.equal(result.calls.length, 1);
  assert.match(result.summary, /1 possible match/);
  assert.doesNotMatch(result.summary + lookup.label,/456789/);
  const retry = documentLookup("all dates",result.archive.query,false);
  assert.equal(retry.query.term,"IP456789");
  assert.equal(retry.query.since,undefined);
});

test("absent capture is distinct from unavailable history and an unavailable archive", async t => {
  const fetch = t.mock.method(global,"fetch",async () => Response.json({checked:0, incomplete:0, items:[]}));
  const ip = documentLookup("IP456789",undefined,false);
  const result = await check(ip, [], async () => ({ok:true,data:[{
    id:"absent",providerSlug:"wati",createdAt:new Date(ip.query.until-1).toISOString(),
  }]}));
  assert.match(result.summary,/0 had saved request data/);
  assert.match((await check(ip,[], async () => ({ok:false}))).summary,/couldn’t check/);
  fetch.mock.mockImplementation(async () => new Response(null,{status:403}));
  let fallback = 0;
  await assert.rejects(check(ip, [], async () => {fallback++;}), /Archive unavailable/);
  assert.equal(fallback,0);
});

test("a lab result always requires a document and an archive hit never triggers a second search", async t => {
  let fallback = 0;
  const requests = async () => {fallback++; return {ok:true,data:[]};};
  const bodies = [];
  t.mock.method(global, "fetch", async (_, init) => {
    const body = JSON.parse(init.body);
    bodies.push(body);
    return Response.json({checked:1, incomplete:0, items:body.op === "ip" ? [{id:"hit"}] : []});
  });
  const ip = documentLookup("IP456789 today",undefined,false);
  assert.equal((await check(ip,[],requests)).archive.items.length,1);
  const lab = documentLookup("his PCV above 30",ip.query,false);
  const result = await check(lab,[],requests);
  assert.deepEqual(bodies[1].patient,{op:"ip",term:"IP456789"});
  assert.equal(result.archive.items.length,0);
  assert.equal(fallback,0);
});

test("attached PDFs are searched on device, including quoted names", async t => {
  const fetch = t.mock.method(global,"fetch",unexpected);
  const files = [{name:"synthetic.pdf",pages:["Patient Name: Sam Example\nIP456789\nPCV 32"]}];
  for(const q of ['patient name "Sam Example"', 'PCV above 30 for IP456789', 'IP456789']){
    const result = await check(documentLookup(q,undefined,true),files);
    assert.equal(result.local[0].file,"synthetic.pdf");
    assert.doesNotMatch(result.summary,/Sam Example|456789|synthetic/);
  }
  const dated = await check(documentLookup("IP456789 today",undefined,true),files);
  assert.match(dated.summary,/Remove the date/);
  assert.equal(fetch.mock.callCount(),0);
  assert.equal(documentLookup('WATI "Example" last month',undefined,true),undefined);
  assert.equal(documentLookup('patient name Sam Example archive',undefined,true).local,false);
});
