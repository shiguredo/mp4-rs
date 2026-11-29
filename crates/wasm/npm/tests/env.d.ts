// Vite の `?url` インポートで返る URL の型を宣言する。
declare module "*?url" {
  const url: string;
  export default url;
}
