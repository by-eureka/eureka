// Opt-in: inspect an existing project's proof file with the real sandbox/Lean.
// EUREKA_TEST_PROJECT + the four EUREKA_TEST_* runtime variables; no paid model.
const fs=require('node:fs/promises'),path=require('node:path'),http=require('node:http'),assert=require('node:assert/strict'),{once}=require('node:events');
const {snapshotProject,projectSpec}=require('../dist/src/project'),{buildInvocation}=require('../dist/src/invocation'),{launchController}=require('../dist/src/controller'),{TraceReader}=require('../dist/src/trace');
(async()=>{
 const root=process.env.EUREKA_TEST_PROJECT,run=process.env.EUREKA_TEST_OUTPUT,spec=await projectSpec(root);assert.ok(spec);
 await fs.mkdir(path.join(run,'store'),{recursive:true});await snapshotProject(root,path.join(run,'template'),spec,spec.files);
 const original=await Promise.all(spec.files.map(f=>fs.readFile(path.join(root,f),'utf8')));let requests=0;
 const server=http.createServer(async(req,res)=>{for await(const _ of req){};requests++;
 const calls=requests===1?spec.files.map(f=>['lean_sync',{path:f}]):[['finish_report',{note:'Inspected the configured proof file with Lean; declarations elaborate with intended dataset proof holes. No source edits.'}]];
 const events=calls.map(([name,args],i)=>({type:'response.output_item.done',item:{type:'function_call',call_id:`${requests}-${i}`,name,arguments:JSON.stringify(args)}}));events.push({type:'response.completed',response:{usage:{input_tokens:10,output_tokens:10}}});res.writeHead(200,{'Content-Type':'text/event-stream'});res.end(events.map(e=>`data: ${JSON.stringify(e)}\n\n`).join(''));});
 server.listen(0,'127.0.0.1');await once(server,'listening');
 const settings={harnessPath:process.env.EUREKA_TEST_HARNESS,packagesPath:process.env.EUREKA_TEST_PACKAGES,image:process.env.EUREKA_TEST_IMAGE,baseUrl:`http://127.0.0.1:${server.address().port}`,model:'scripted-package-test',noBearerAuth:true,logprobs:false,maxTurns:3,maxOutputTokens:500,agents:1,memoryMiB:4096,cpus:2,effort:'low'};
 const child=launchController(buildInvocation(settings,run,'learn','Inspect the configured declarations with Lean and report their state.'),run),timer=setTimeout(()=>child.kill('SIGTERM'),180000);
 try{const[code]=await once(child,'close');assert.equal(code,0,await fs.readFile(path.join(run,'run.log'),'utf8'));const reader=new TraceReader(path.join(run,'trace.jsonl'));await reader.read();const checks=reader.events.filter(e=>e.event==='tool'&&e.data.name==='lean_sync');assert.equal(checks.length,spec.files.length);for(const e of checks)assert.equal(e.data.summary?.errors,0,JSON.stringify(e.data));assert.ok([...reader.agents.values()].some(a=>a.status==='reported'));for(let i=0;i<spec.files.length;i++)assert.equal(await fs.readFile(path.join(root,spec.files[i]),'utf8'),original[i]);await fs.writeFile(path.join(run,'result.json'),JSON.stringify({passed:true,project:root,image:settings.image,requests,leanErrors:0,workspaceUnchanged:true},null,2));console.log('PASS: '+root);}
 finally{clearTimeout(timer);if(child.exitCode===null)child.kill('SIGTERM');await new Promise(r=>server.close(r));}
})().catch(e=>{console.error(e);process.exitCode=1});
