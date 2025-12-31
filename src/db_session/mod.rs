use std::io::{BufRead, Write};
use thiserror::Error;
use tracing::info;

#[derive(Debug, Error)]
pub enum SqlSessionError {
    #[error("IO Error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("SQL Execution Error: {0}")]
    ExecError(String),
}

pub trait SqlSession {
    fn exec(&mut self, sql: &str) -> Result<String, SqlSessionError>;
}

pub struct DuckdbSubProcessExecutor {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<std::process::ChildStdout>,
}

impl Drop for DuckdbSubProcessExecutor {
    fn drop(&mut self) {
        // 尝试终止子进程
        let _ = self.child.kill();
        // 等待子进程结束,避免僵尸进程
        let _ = self.child.wait();
    }
}

impl DuckdbSubProcessExecutor {
    pub fn new() -> Self {
        use std::process::{Command, Stdio};

        // 使用 sh 来重定向 stderr 到 stdout
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("duckdb --interactive 2>&1") // 2>&1 将 stderr 重定向到 stdout
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("Failed to start DuckDB subprocess");

        let stdin = child.stdin.take().expect("Failed to open stdin");
        let stdout = std::io::BufReader::new(child.stdout.take().expect("Failed to open stdout"));

        DuckdbSubProcessExecutor {
            child,
            stdin,
            stdout,
        }
    }
}

impl SqlSession for DuckdbSubProcessExecutor {
    fn exec(&mut self, sql: &str) -> Result<String, SqlSessionError> {
        const END_MARKER: &str = "___DUCKDB_EXEC_END___";

        // 发送用户的 SQL
        writeln!(self.stdin, "{}", sql).map_err(|e| SqlSessionError::IoError(e))?;
        // 发送标记查询
        writeln!(self.stdin, "SELECT '{}';", END_MARKER)?;
        self.stdin.flush()?;

        let mut lines = Vec::new();
        let mut line = String::new();
        let mut marker_count = 0;

        // 读取输出直到遇到标记两次
        loop {
            line.clear();
            let bytes_read = self.stdout.read_line(&mut line)?;

            // 如果没有读到数据，说明进程可能已结束
            if bytes_read == 0 {
                return Err(SqlSessionError::ExecError(
                    "DuckDB subprocess terminated unexpectedly".to_string(),
                ));
            }

            // 检查是否包含结束标记
            if line.contains(END_MARKER) {
                marker_count += 1;

                if marker_count == 1 {
                    // 第一次遇到标记：移除最后一个元素（标记表格的开头行）
                    if !lines.is_empty() {
                        lines.pop();
                    }
                } else if marker_count == 2 {
                    // 第二次遇到标记：标记表格已完全输出，可以退出了
                    break;
                }

                continue; // 不添加包含标记的行到输出
            }

            // 如果还没遇到标记，继续收集输出
            if marker_count == 0 {
                lines.push(line.clone());
            }
            // 如果已经遇到第一次标记，跳过标记表格的其他行
        }

        let output = lines.join("");
        info!("Received output: {}", output);

        Ok(output.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // #[test]
    // fn test_duckdb_executor_new() {
    //     // 测试创建 DuckDB 执行器
    //     let executor = DuckdbSubProcessExecutor::new();
    //     // 如果能成功创建，说明 DuckDB 子进程启动成功
    //     drop(executor);
    // }

    #[test]
    fn test_simple_query() {
        // 测试简单的 SQL 查询
        let mut executor = DuckdbSubProcessExecutor::new();
        let result = executor.exec("SELECT 1 + 1;");

        assert!(result.is_ok(), "Query should succeed");
        let output = result.unwrap();
        // 输出应该包含结果
        assert!(!output.is_empty(), "Output should not be empty");

        info!("Query output: {}", output);

        drop(executor)
    }

    #[test]
    fn test_create_table_and_insert() {
        // 测试创建表和插入数据
        let mut executor = DuckdbSubProcessExecutor::new();

        // 创建表
        let result = executor.exec("CREATE TABLE test_table (id INTEGER, name VARCHAR);");
        assert!(result.is_ok(), "CREATE TABLE should succeed");

        // 插入数据
        let result = executor.exec("INSERT INTO test_table VALUES (1, 'Alice'), (2, 'Bob');");
        assert!(result.is_ok(), "INSERT should succeed");

        // 查询数据
        let result = executor.exec("SELECT * FROM test_table;");
        assert!(result.is_ok(), "SELECT should succeed");
        let output = result.unwrap();
        assert!(
            output.contains("Alice") || output.contains("Bob"),
            "Output should contain inserted data"
        );
        drop(executor);
    }

    #[test]
    fn test_multiple_queries() {
        // 测试多次执行查询
        let mut executor = DuckdbSubProcessExecutor::new();

        for i in 1..=5 {
            let sql = format!("SELECT {};", i);
            let result = executor.exec(&sql);
            assert!(result.is_ok(), "Query {} should succeed", i);
        }
    }

    #[test]
    fn test_error_handling() {
        // 测试错误处理 - 使用无效的 SQL
        let mut executor = DuckdbSubProcessExecutor::new();
        let result = executor.exec("INVALID SQL STATEMENT;");

        // DuckDB 会返回包含错误信息的输出
        assert!(result.is_ok(), "Should return Ok with error message");
        let output = result.unwrap();
        info!("Error output: {}", output);

        // 验证输出包含错误信息
        assert!(
            output.contains("Error") || output.contains("error"),
            "Output should contain error message: {}",
            output
        );
        drop(executor);
    }

    #[test]
    fn test_aggregate_functions() {
        // 测试聚合函数
        let mut executor = DuckdbSubProcessExecutor::new();

        let result = executor.exec("SELECT SUM(x) FROM (VALUES (1), (2), (3), (4), (5)) AS t(x);");
        assert!(result.is_ok(), "Aggregate query should succeed");
        let output = result.unwrap();
        assert!(!output.is_empty(), "Output should not be empty");

        drop(executor);
    }
}
