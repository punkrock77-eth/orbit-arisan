import * as StellarSdk from '@stellar/stellar-sdk';
const {Keypair,Networks,TransactionBuilder,Operation,Address,nativeToScVal,scValToNative,rpc,BASE_FEE,Asset}=StellarSdk;
const server=new rpc.Server('https://soroban-testnet.stellar.org');
const CONTRACT='CDBAFI6DDAFRDW4AFARDCUAG3K4WSJVS7ODP45CFBKLL4AIOHQYRBKTO';
const PASS=Networks.TESTNET;
// Freighter API mock: same interface frontend calls, throwaway keys in memory only
function freighter(kp){return{
 isConnected:async()=>({isConnected:true}),
 requestAccess:async()=>({address:kp.publicKey()}),
 signTransaction:async(xdr,{networkPassphrase,address})=>{
   if(networkPassphrase!==PASS) return {error:'wrong network'};
   if(address!==kp.publicKey()) return {error:'address mismatch'};
   const tx=TransactionBuilder.fromXDR(xdr,networkPassphrase); tx.sign(kp);
   return {signedTxXdr:tx.toXDR()};}
}}
const org=Keypair.random(), mem=Keypair.random();
const wallets={[org.publicKey()]:freighter(org),[mem.publicKey()]:freighter(mem)};
const txs={};
async function fund(kp){const r=await fetch(`https://friendbot.stellar.org?addr=${kp.publicKey()}`); if(!r.ok) throw new Error('friendbot '+r.status); return (await r.json()).hash;}
async function invoke(label,addr,fn,args){
 const acct=await server.getAccount(addr);
 const tx=new TransactionBuilder(acct,{fee:BASE_FEE,networkPassphrase:PASS}).addOperation(Operation.invokeContractFunction({contract:CONTRACT,function:fn,args})).setTimeout(120).build();
 const sim=await server.simulateTransaction(tx);
 if(rpc.Api.isSimulationError(sim)) throw new Error(label+' sim: '+sim.error);
 let prep=rpc.assembleTransaction(tx,sim).build();
 const f=wallets[addr];
 const conn=await f.isConnected(); if(!conn.isConnected) throw new Error('not connected');
 const acc=await f.requestAccess(); if(acc.address!==addr) throw new Error('access addr');
 const signed=await f.signTransaction(prep.toXDR(),{networkPassphrase:PASS,address:addr});
 if(!signed.signedTxXdr) throw new Error(label+' sign: '+signed.error);
 prep=TransactionBuilder.fromXDR(signed.signedTxXdr,PASS);
 const sent=await server.sendTransaction(prep);
 if(sent.status==='ERROR') throw new Error(label+' send error');
 for(let i=0;i<30;i++){await new Promise(r=>setTimeout(r,2000));const g=await server.getTransaction(sent.hash);
  if(g.status==='SUCCESS'){txs[label]=sent.hash;console.log(label,'SUCCESS',sent.hash);return g.returnValue?scValToNative(g.returnValue):null;}
  if(g.status==='FAILED') throw new Error(label+' FAILED '+sent.hash);}
 throw new Error(label+' timeout');
}
const A=a=>new Address(a).toScVal(), u64=n=>nativeToScVal(BigInt(n),{type:'u64'}),u32=n=>nativeToScVal(n,{type:'u32'}),i128=n=>nativeToScVal(BigInt(n),{type:'i128'});
console.log('organizer',org.publicKey()); console.log('member2',mem.publicKey());
console.log('fund org',await fund(org)); console.log('fund mem',await fund(mem));
const token=Asset.native().contractId(PASS);
const id=await invoke('create_circle',org.publicKey(),'create_circle',[A(org.publicKey()),A(token),i128(10000000n),u32(2),u64(3600)]);
console.log('circleId',id.toString());
await invoke('join',mem.publicKey(),'join',[u64(id),A(mem.publicKey())]);
await invoke('start',org.publicKey(),'start_circle',[u64(id),A(org.publicKey())]);
for(let round=0;round<2;round++){
 await invoke('contribute_r'+round+'_org',org.publicKey(),'contribute',[u64(id),A(org.publicKey())]);
 await invoke('contribute_r'+round+'_mem',mem.publicKey(),'contribute',[u64(id),A(mem.publicKey())]);
 await invoke('payout_r'+round,org.publicKey(),'payout_round',[u64(id)]);
}
// negative checks
const bad=await wallets[org.publicKey()].signTransaction('AAAA',{networkPassphrase:'Public Global Stellar Network ; September 2015',address:org.publicKey()}).catch(e=>({error:e.message}));
console.log('wrong-network rejected:',JSON.stringify(bad));
// final state read
const acct=await server.getAccount(org.publicKey());
const tx=new TransactionBuilder(acct,{fee:BASE_FEE,networkPassphrase:PASS}).addOperation(Operation.invokeContractFunction({contract:CONTRACT,function:'get_circle',args:[u64(id)]})).setTimeout(120).build();
const sim=await server.simulateTransaction(tx);
const c=scValToNative(sim.result.retval);
console.log('FINAL',JSON.stringify(c,(k,v)=>typeof v==='bigint'?v.toString():v));
console.log('TXS',JSON.stringify(txs,null,1));
