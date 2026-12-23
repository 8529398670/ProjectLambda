import { show } from "./view.js";

await host.ready;
show( host.view );
host.on( "view" , show );
document.documentElement.dataset.started = "yes";
