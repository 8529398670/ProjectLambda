// Runs a real host with a folder of its own, set up and with the test apps.
import { execFile , spawn } from "node:child_process";
import { randomInt } from "node:crypto";
import { mkdir , mkdtemp , rm , writeFile } from "node:fs/promises";
import { createServer , request as sendOn } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";

const here = import.meta.dirname;
const testApps = path.join( here , "../../test-apps" );
const program = path.join( here , "../../target/debug/host" );
const run = promisify( execFile );

async function listen( server ) {
     await new Promise( ( resolve ) => server.listen( 0 , "127.0.0.1" , resolve ) );
     return server.address().port;
}

async function freePort() {
     const server = createServer();
     const port = await listen( server );
     await new Promise( ( resolve ) => server.close( resolve ) );
     return port;
}

// openTunnel stands in for Cloudflare: it takes the browser's requests and hands
// them on. It makes every request one of another visitor, so that the tests do not
// use up what one visitor gets in a minute.
async function openTunnel( port ) {
     const server = createServer( ( request , answer ) => {
          const visitor = [ 10 , randomInt( 256 ) , randomInt( 256 ) , randomInt( 256 ) ].join( "." );
          const onward = sendOn( {
               host: "127.0.0.1",
               port,
               method: request.method,
               path: request.url,
               headers: { ...request.headers , "cf-connecting-ip": visitor },
          } , ( got ) => {
               answer.writeHead( got.statusCode , got.headers );
               got.pipe( answer );
          } );
          // Without the host there is no answer at all.
          onward.on( "error" , () => request.socket.destroy() );
          request.pipe( onward );
     } );
     return { server , port: await listen( server ) };
}

export class TestHost {
     static async start() {
          const host = new TestHost();
          host.folder = await mkdtemp( path.join( tmpdir() , "host-" ) );
          host.port = await freePort();
          host.tunnel = await openTunnel( host.port );
          host.address = `http://localhost:${host.tunnel.port}`;
          await mkdir( path.join( host.folder , "config" ) );
          await writeFile( path.join( host.folder , "config/config.yaml" ) , [
               `address: ${host.address}`,
               `listen: {port: ${host.port}}`,
               `repos: {test: {folder: ${JSON.stringify( path.join( here , "repo" ) )}}, test-apps: {folder: ${JSON.stringify( testApps )}}}`,
          ].join( "\n" ) );
          await host.launch();

          const cookie = await host.useLink();
          const { csrf } = await host.send( "session.me" , {} , { cookie } );
          await host.send( "setup.finish" , { name: "Sam" , instance: "Home" } , { cookie , csrf } );
          const apps = [ path.join( here , "app.yaml" ) , path.join( here , "hostile.yaml" ) , path.join( testApps , "setup/todo.yaml" ) ];
          for ( const app of apps ) await host.command( "add-app" , app );
          return host;
     }

     async launch() {
          this.log = "";
          this.process = spawn( program , [ "serve" ] , { cwd: this.folder , stdio: [ "ignore" , "pipe" , "pipe" ] } );
          for ( const stream of [ this.process.stdout , this.process.stderr ] ) stream.on( "data" , ( data ) => { this.log += data; } );
          for ( let tries = 0; tries < 200; tries++ ) {
               if ( this.process.exitCode !== null ) break;
               const answer = await fetch( `http://127.0.0.1:${this.port}/_host/health` ).catch( () => null );
               if ( answer?.ok ) return;
               await sleep( 50 );
          }
          throw new Error( `the host did not start:\n${this.log}` );
     }

     async halt() {
          const ended = new Promise( ( resolve ) => this.process.once( "exit" , resolve ) );
          this.process.kill( "SIGTERM" );
          // A second signal ends it without waiting for connections that are open.
          const timer = setTimeout( () => this.process.kill( "SIGTERM" ) , 500 );
          await ended;
          clearTimeout( timer );
     }

     async stop() {
          await this.halt();
          this.tunnel.server.closeAllConnections();
          this.tunnel.server.close();
          await rm( this.folder , { recursive: true } );
     }

     async command( ...words ) {
          return ( await run( program , words , { cwd: this.folder } ) ).stdout.trim();
     }

     // send uses a verb without a browser.
     async send( verb , input , { cookie = "" , csrf } = {} ) {
          const answer = await fetch( `http://127.0.0.1:${this.port}/_host/api` , {
               method: "POST",
               headers: { "Content-Type": "application/json" , Origin: this.address , Cookie: cookie },
               body: JSON.stringify( { verb , input , csrf } ),
          } );
          const envelope = await answer.json();
          if ( envelope.error ) throw new Error( `${verb}: ${JSON.stringify( envelope.error )}` );
          this.cookie = answer.headers.get( "Set-Cookie" )?.split( ";" )[ 0 ];
          return envelope.result;
     }

     // useLink signs in and gives the cookie.
     async useLink() {
          const link = ( await this.command( "owner-link" ) ).split( "#link=" )[ 1 ];
          await this.send( "links.use" , { link } );
          return this.cookie;
     }
}

// OtherSite is a site that is not the host. It writes down what reaches it.
export class OtherSite {
     static async start() {
          const site = new OtherSite();
          site.hits = [];
          site.server = createServer( ( request , answer ) => {
               site.hits.push( request.url );
               const to = new URL( request.url , "http://other" ).searchParams.get( "frame" );
               answer.setHeader( "Content-Type" , "text/html" );
               answer.setHeader( "Access-Control-Allow-Origin" , "*" );
               answer.end( to ? `<!doctype html><h1>Other</h1><iframe src="${to}"></iframe>` : "<!doctype html><h1>Other</h1>" );
          } );
          site.address = `http://127.0.0.1:${await listen( site.server )}`;
          return site;
     }

     stop() {
          this.server.closeAllConnections();
          return new Promise( ( resolve ) => this.server.close( resolve ) );
     }
}
