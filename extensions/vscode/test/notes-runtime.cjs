// Opt-in real Docker/Lean check for a two-note batch, using a scripted endpoint.
const fs=require('node:fs/promises'), path=require('node:path'), http=require('node:http'), assert=require('node:assert/strict');
const {once}=require('node:events');
const {snapshotProject}=require('../dist/src/project'),{collectNotes,notesPrompt,writeNotesInput}=require('../dist/src/notes');
const {buildInvocation}=require('../dist/src/invocation'),{launchController}=require('../dist/src/controller'),{TraceReader}=require('../dist/src/trace');
(async()=>{
 const output=process.env.EUREKA_TEST_OUTPUT;assert.ok(output);await fs.mkdir(output,{recursive:true});
 const root=path.join(output,'project');await fs.mkdir(root);await fs.mkdir(path.join(output,'notes'));
 for(const [file,text]of Object.entries({'lean-toolchain':'leanprover/lean4:v4.35.0\n','lakefile.toml':'name="notes_demo"\n[[lean_lib]]\nname="Demo"\n','lake-manifest.json':'{"version":"1.1.0","packagesDir":".lake/packages","packages":[],"name":"notes_demo","lakeDir":".lake"}'}))await fs.writeFile(path.join(root,file),text);
 await fs.writeFile(path.join(output,'notes/first.md'),'For every natural n, n + 0 = n.');await fs.writeFile(path.join(output,'notes/second.tex'),'For every natural n, 0 + n = n.');
 const plan=await collectNotes([path.join(output,'notes')],'Demo/Notes'), files=plan.sources.map(s=>s.output);
 const run=path.join(output,'run');await fs.mkdir(path.join(run,'store'),{recursive:true});
 await snapshotProject(root,path.join(run,'template'),{files,prepared:false,verification:{challenge_module:'EurekaVSCode.Challenge',solution_module:'EurekaVSCode.Solution',theorem_names:['EurekaVSCode.notesAnchor'],permitted_axioms:[]}},files,Object.fromEntries(files.map(f=>[f,'-- Pending translation\n'])));await writeNotesInput(path.join(run,'template'),plan);
 let requests=0;const server=http.createServer(async(req,res)=>{for await(const _ of req){};requests++;
 const calls=requests===1?plan.sources.map(s=>['read_file',{path:s.input}]):requests===2?files.map((f,i)=>['write_file',{path:f,content:`theorem note_${i} (n : Nat) : ${i?'0 + n':'n + 0'} = n := by omega\n`}]):[['finish_report',{note:'Both source notes processed; note_0 and note_1 checked with Lean. No unresolved proofs. Translation proposals for human review.'}]];
 const events=calls.map(([name,args],i)=>({type:'response.output_item.done',item:{type:'function_call',call_id:`${requests}-${i}`,name,arguments:JSON.stringify(args)}}));events.push({type:'response.completed',response:{usage:{input_tokens:10,output_tokens:10}}});res.writeHead(200,{'Content-Type':'text/event-stream'});res.end(events.map(e=>`data: ${JSON.stringify(e)}\n\n`).join(''));});
 server.listen(0,'127.0.0.1');await once(server,'listening');
 const settings={harnessPath:process.env.EUREKA_TEST_HARNESS,packagesPath:process.env.EUREKA_TEST_PACKAGES,image:process.env.EUREKA_TEST_IMAGE,baseUrl:`http://127.0.0.1:${server.address().port}`,model:'scripted-notes-test',noBearerAuth:true,logprobs:false,maxTurns:5,maxOutputTokens:500,agents:1,memoryMiB:2048,cpus:1,effort:'low'};
 const child=launchController(buildInvocation(settings,run,'autoformalize',notesPrompt(plan)),run),timeout=setTimeout(()=>child.kill('SIGTERM'),120000);
 try{const [code]=await once(child,'close');assert.equal(code,0,await fs.readFile(path.join(run,'run.log'),'utf8'));const reader=new TraceReader(path.join(run,'trace.jsonl'));await reader.read();const agent=[...reader.agents.values()].find(a=>a.status==='reported');assert.ok(agent?.candidate);for(const file of files)assert.match(await fs.readFile(path.join(agent.candidate,file),'utf8'),/by omega/);assert.equal(await fs.stat(path.join(root,'Demo')).catch(()=>null),null);await fs.writeFile(path.join(output,'result.json'),JSON.stringify({passed:true,requests,reported:true,independentlyVerified:false,workspaceUnchanged:true,files},null,2));console.log('PASS: notes read in real sandbox, both Lean modules elaborated, report saved, workspace unchanged.');}
 finally{clearTimeout(timeout);if(child.exitCode===null)child.kill('SIGTERM');await new Promise(r=>server.close(r));}
})().catch(e=>{console.error(e);process.exitCode=1});
