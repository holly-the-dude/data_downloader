"use strict";
// Produces a binary-only Downloader/<platform> tree plus a checksummed archive.
const fs=require("node:fs"), path=require("node:path"), os=require("node:os"), crypto=require("node:crypto");
const {spawnSync,execFileSync}=require("node:child_process");
const root=path.resolve(__dirname,"..");
const args=process.argv.slice(2);const targetIndex=args.indexOf("--target");const target=targetIndex>=0?args[targetIndex+1]:null;
if(targetIndex>=0&&!target)throw new Error("--target requires a Rust target triple");
const platform=process.platform==="win32"?"Windows":process.platform==="darwin"?"macOS":process.platform==="linux"?"Linux":null;
if(!platform)throw new Error("Build on Windows, macOS, or Linux");
const arch=target?.startsWith("universal-")?"universal":target?.startsWith("x86_64-")?"x86_64":target?.startsWith("aarch64-")?"arm64":process.arch==="x64"?"x86_64":process.arch==="arm64"?"arm64":null;
if(!arch)throw new Error("Only x86-64, ARM64, and universal macOS releases are supported");
const label=`${platform}-${arch}`, version=JSON.parse(fs.readFileSync(path.join(root,"package.json"),"utf8")).version;
if(target&&!target.includes(platform==="Windows"?"windows-msvc":platform==="macOS"?"apple-darwin":"linux-gnu"))throw new Error("Build this release on its native operating system with a matching target");
function run(program,argv,options={}){const result=spawnSync(program,argv,{cwd:root,stdio:"inherit",...options});if(result.error)throw result.error;if(result.status!==0)throw new Error(`${program} failed (${result.status})`);}
const buildArgs=[path.join(root,"node_modules/@tauri-apps/cli/tauri.js"),"build","--features","desktop",...args];
if(platform==="Windows")buildArgs.push("--no-bundle");else buildArgs.push("--bundles",platform==="macOS"?"app":"appimage");
run(process.execPath,buildArgs,{env:{...process.env,APPIMAGE_EXTRACT_AND_RUN:"1"}});
const metadata=JSON.parse(execFileSync("cargo",["metadata","--format-version","1","--no-deps","--manifest-path",path.join(root,"src-tauri/Cargo.toml")],{cwd:root,encoding:"utf8"}));
const output=path.join(metadata.target_directory,...(target?[target]:[]),"release");
const releases=path.join(root,"dist/releases");fs.mkdirSync(releases,{recursive:true});
const temporary=fs.mkdtempSync(path.join(os.tmpdir(),"library-downloader-release-"));
try{
 const tree=path.join(temporary,"Downloader"),destination=path.join(tree,label);fs.mkdirSync(destination,{recursive:true});
 if(platform==="Windows"){
  fs.copyFileSync(path.join(output,"library-usb-downloader.exe"),path.join(destination,"Library-Downloader.exe"));
  if(process.env.LIBRARY_WEBVIEW2_DIR){const runtime=path.resolve(process.env.LIBRARY_WEBVIEW2_DIR);if(!fs.existsSync(path.join(runtime,"msedgewebview2.exe")))throw new Error("LIBRARY_WEBVIEW2_DIR must contain an extracted matching-architecture fixed WebView2 runtime");fs.cpSync(runtime,path.join(destination,"WebView2Runtime"),{recursive:true,dereference:true});}
 }else if(platform==="macOS")fs.cpSync(path.join(output,"bundle/macos/Library USB Downloader.app"),path.join(destination,"Library USB Downloader.app"),{recursive:true,dereference:true});
 else{const images=fs.readdirSync(path.join(output,"bundle/appimage")).filter(name=>name.endsWith(".AppImage"));if(images.length!==1)throw new Error("Expected exactly one built AppImage");const file=path.join(destination,"Library-Downloader.AppImage");fs.copyFileSync(path.join(output,"bundle/appimage",images[0]),file);fs.chmodSync(file,0o755);}
 fs.copyFileSync(path.join(root,"LICENSE"),path.join(destination,"LICENSE"));
 fs.writeFileSync(path.join(destination,"START-HERE.txt"),`Library USB Downloader ${version}\n\nOpen the application for this computer, choose the Library USB root, and add content.\nNo Rust, Node.js, Python, Podman, or Visual Studio is needed to use these binaries.\nWindows needs WebView2 (or the bundled WebView2Runtime folder). Linux needs a compatible desktop/graphics stack and may need FUSE.\nCloning requires administrator approval and a spare disk at least as large as the full source disk. Run the app from the computer before cloning either USB.\nFinish or cancel work, close the app, and safely eject the USB. Return it to the Library and restart the Library to refresh readers.\n`);
 const files=[];
 function walk(directory){for(const entry of fs.readdirSync(directory,{withFileTypes:true})){const file=path.join(directory,entry.name);if(entry.isDirectory())walk(file);else if(entry.isFile()){const data=fs.readFileSync(file),stat=fs.statSync(file);files.push({path:path.relative(tree,file).split(path.sep).join("/"),size:stat.size,sha256:crypto.createHash("sha256").update(data).digest("hex"),mode:stat.mode&0o777});}else throw new Error("Portable releases cannot contain symlinks or special files");}}
 walk(destination);files.sort((a,b)=>a.path.localeCompare(b.path));
 const manifest={schema:1,version,platform:label,files};fs.writeFileSync(path.join(tree,`manifest.${label}.json`),JSON.stringify(manifest,null,2)+"\n");
 const portable=path.join(root,"dist/portable/Downloader");fs.mkdirSync(portable,{recursive:true});
 fs.rmSync(path.join(portable,label),{recursive:true,force:true});fs.cpSync(destination,path.join(portable,label),{recursive:true,force:true});fs.copyFileSync(path.join(tree,`manifest.${label}.json`),path.join(portable,`manifest.${label}.json`));
 const extension=platform==="Linux"?"tar.gz":"zip",name=`library-downloader-${version}-${label}.${extension}`,archive=path.join(releases,name);
 if(fs.existsSync(archive))fs.unlinkSync(archive);
 if(platform==="Linux")run("tar",["-czf",archive,"-C",temporary,"Downloader"]);
 else if(platform==="macOS")run("/usr/bin/ditto",["-c","-k","--keepParent",tree,archive]);
 else{const quote=s=>`'${s.replaceAll("'","''")}'`;run("powershell.exe",["-NoProfile","-NonInteractive","-Command",`Compress-Archive -LiteralPath ${quote(tree)} -DestinationPath ${quote(archive)} -Force`]);}
 const digest=crypto.createHash("sha256").update(fs.readFileSync(archive)).digest("hex");fs.writeFileSync(`${archive}.sha256`,`${digest}  ${name}\n`);
 console.log(`Portable binaries: ${path.join(portable,label)}\nRelease archive: ${archive}`);
}finally{fs.rmSync(temporary,{recursive:true,force:true});}
